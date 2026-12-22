import assert from "node:assert/strict";
import test from "node:test";
import type { NoteTemplate } from "../api.ts";
import { isNoteTemplate, S } from "../strings.ts";
import { demoApi, demoEvents } from "./devPreview.ts";
import { FAILED_CLIP_TEXT } from "./transcriptEdits.ts";

test("preview subtitle import stays transcript-only after speaker and text edits", async () => {
  const meta = await demoApi.importTranscript("Captions.VTT");
  try {
    const meeting = await demoApi.getMeeting(meta.id);
    assert.equal(meta.status, "ready");
    assert.equal(meta.source, "imported");
    assert.equal(meta.audio_deleted_at, null);
    assert.equal(meta.can_transcribe, false);
    assert.equal(meeting.audio_path, "");
    assert.equal(meeting.audio_deletion_at, null);
    const renamed = await demoApi.renameSpeaker(meta.id, meeting.speakers[0].label, "Rina");
    assert.equal(renamed.audio_path, "");
    const edited = await demoApi.editSegmentText(meta.id, 0, "New pilot discussion");
    assert.equal(edited.audio_path, "");
    assert.equal(edited.transcript?.segments[0].text, "New pilot discussion");
    assert.equal(edited.notes?.outdated, true);
    await demoApi.exportMeeting(meta.id, "html", "Captions.html");
    await assert.rejects(demoApi.transcribe(meta.id, null), /imported without audio/);
    await assert.rejects(demoApi.retrySegment(meta.id, 0, null), /imported without audio/);
    await assert.rejects(demoApi.deleteAudio(meta.id), /imported without audio/);
  } finally {
    await demoApi.deleteMeeting(meta.id);
  }
});

test("preview searches across meetings and includes targets for transcript and tagged hits", async () => {
  assert.deepEqual(await demoApi.searchMeetings("  "), []);
  const all = await demoApi.searchMeetings("invite");
  assert.ok(new Set(all.map(({ meeting_id }) => meeting_id)).size > 1);
  assert.ok(all.filter(({ meeting_id, kind }) => meeting_id === "preview-product-sync" && kind === "transcript").length <= 5);
  const [result] = await demoApi.searchMeetings("Rafi regional escalation", 1);
  assert.equal(result?.meeting_id, "preview-support");
  assert.equal(result.kind, "transcript");
  assert.equal(result.segment_index, 13);
  const { transcript } = await demoApi.getMeeting(result.meeting_id);
  assert.equal(result.timestamp_s, transcript?.segments[13].start);

  const tagged = await demoApi.searchMeetings("#decision invite");
  assert.deepEqual(new Set(tagged.map(({ kind }) => kind)), new Set(["marker", "bookmark", "notes"]));
  assert.ok(tagged.every((hit) => hit.kind === "notes" || hit.tag === "decision"));
  const [scratchpad] = await demoApi.searchMeetings("Jakarta rota");
  assert.equal(scratchpad?.kind, "scratchpad");
  assert.equal(scratchpad.meeting_id, "preview-support");
});

test("preview answers from the requested meetings and can cancel a pending question", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const original = await demoApi.getSettings();
  t.after(() => demoApi.saveSettings(original));
  await demoApi.saveSettings({ ...original, redact_pii_for_cloud: true });
  const previewDrafts: string[] = [];
  const scopedRequest = demoApi.askMeetings(S.askStarters[0], "preview-product-sync", (draft) => {
    previewDrafts.push(draft);
  });
  t.mock.timers.tick(350);
  const scoped = await scopedRequest;
  assert.ok(previewDrafts.length > 0);
  assert.ok(previewDrafts.every((draft, i) => draft.length > 0 && scoped.answer.startsWith(draft) && (i === 0 || draft.length > previewDrafts[i - 1].length)));
  assert.equal(scoped.model, "Preview");
  assert.match(scoped.answer, /Limit the first pilot/);
  assert.ok(scoped.citations.every(({ meeting_id }) => meeting_id === "preview-product-sync"));
  assert.equal(scoped.searched_meetings, 1);
  assert.equal(scoped.redacted_items, 3);

  await demoApi.saveSettings({ ...original, redact_pii_for_cloud: false });
  const crossing = demoApi.askMeetings("How should we route billing escalations?", null);
  t.mock.timers.tick(350);
  const answer = await crossing;
  const citation = answer.citations[0];
  assert.equal(citation.meeting_id, "preview-support");
  assert.equal(citation.segment_index, 13);
  assert.equal(citation.timestamp_s, (await demoApi.getMeeting(citation.meeting_id)).transcript?.segments[13].start);
  assert.equal(answer.redacted_items, 0);

  const cancelled = assert.rejects(demoApi.askMeetings("What was discussed?", null), /cancelled/);
  await assert.rejects(demoApi.askMeetings("Another question", null), /in progress/);
  await demoApi.cancelAsk();
  await cancelled;
});

test("preview pauses both tracks and stops at the active duration", async (t) => {
  let now = 1_000;
  t.mock.method(performance, "now", () => now);
  t.mock.timers.enable({ apis: ["setInterval"] });
  const levels: string[] = [];
  const drafts: number[] = [];
  const stopLevels = await demoEvents.recordingLevel(({ track }) => levels.push(track));
  const stopDrafts = await demoEvents.liveDraft(({ end }) => drafts.push(end));
  t.after(() => { stopLevels(); stopDrafts(); });
  await assert.rejects(demoApi.pauseRecording(), /No recording/);
  await assert.rejects(demoApi.setMiniHud(true), /No recording/);
  const { meta } = await demoApi.startRecording("Pause test", "online", true);
  assert.equal(await demoApi.setMiniHud(true), true);

  now = 2_250;
  t.mock.timers.tick(220);
  assert.deepEqual(levels, ["mic", "system"]);
  assert.deepEqual(await demoApi.pauseRecording(), { paused: true, elapsed_s: 1.25 });
  now = 12_250;
  t.mock.timers.tick(10_000);
  assert.deepEqual(levels, ["mic", "system"]);
  assert.deepEqual(drafts, []);
  assert.deepEqual(await demoApi.pauseRecording(), { paused: true, elapsed_s: 1.25 });
  assert.deepEqual(await demoApi.resumeRecording(), { paused: false, elapsed_s: 1.25 });

  now = 13_000;
  t.mock.timers.tick(220);
  assert.deepEqual(levels, ["mic", "system", "mic", "system"]);
  assert.deepEqual(drafts, [2]);
  assert.deepEqual(await demoApi.resumeRecording(), { paused: false, elapsed_s: 2 });
  await demoApi.pauseRecording();
  now = 23_000;
  const saved = await demoApi.stopRecording(null);
  assert.ok(saved);
  assert.equal(saved.id, meta.id);
  assert.equal(saved.duration_s, 2);
  await demoApi.cancelJob(meta.id);
  await assert.rejects(demoApi.resumeRecording(), /No recording/);
  assert.equal(await demoApi.setMiniHud(false), false);
});

test("preview reports OpenAI as default developer provider and saves privacy settings", async () => {
  const before = await demoApi.getSettings();
  try {
    assert.equal((await demoApi.processingInfo()).provider, "OpenAI");
    assert.equal(await demoApi.notesDestination(), "OpenAI");
    assert.deepEqual(await demoApi.envProviderStatus(), {
      openai_key: true,
      openrouter_key: false,
      custom_key: false,
      custom_base_url: null,
    });
    await demoApi.saveSettings({ ...before, redact_pii_for_cloud: true, redaction_terms: [" Pilot A ", "pilot a"] });
    assert.deepEqual(await demoApi.getSettings(), {
      ...before, redact_pii_for_cloud: true, redaction_terms: ["Pilot A"],
    });
  } finally {
    await demoApi.saveSettings(before);
  }
});

test("preview switches transcription and notes providers live and normalizes blank fields", async () => {
  const before = await demoApi.getSettings();
  try {
    await demoApi.saveSettings({
      ...before,
      asr_provider: "local",
      notes_provider: "openrouter",
      openrouter_api_key: "  sk-or-demo  ",
      notes_model: "  anthropic/claude-sonnet-4  ",
    });
    assert.deepEqual(await demoApi.processingInfo(), { provider: "Local" });
    assert.equal(await demoApi.notesDestination(), "OpenRouter");
    const saved = await demoApi.getSettings();
    assert.equal(saved.openrouter_api_key, "sk-or-demo");
    assert.equal(saved.notes_model, "anthropic/claude-sonnet-4");

    await demoApi.saveSettings({
      ...saved,
      asr_provider: "custom",
      notes_provider: "custom",
      custom_base_url: "  http://127.0.0.1:11434/v1  ",
      asr_model: "   ",
    });
    assert.deepEqual(await demoApi.processingInfo(), { provider: "Self-hosted", host: "127.0.0.1:11434" });
    assert.equal(await demoApi.notesDestination(), "127.0.0.1:11434");
    assert.equal((await demoApi.getSettings()).asr_model, null);

    await demoApi.saveSettings({
      ...before,
      asr_provider: "local",
      notes_provider: "openrouter",
      openrouter_api_key: "   ",
    });
    assert.equal(await demoApi.notesDestination(), null);
  } finally {
    await demoApi.saveSettings(before);
  }
});

test("preview inbox lists cited open and completed actions and shares the meeting's saved completion state", async () => {
  const items = await demoApi.listActionItems();
  const [first] = items;
  assert.ok(first && !first.completed);
  assert.ok(new Set(items.filter(({ completed }) => !completed).map(({ meeting_id }) => meeting_id)).size > 1);
  assert.ok(new Set(items.filter(({ completed }) => completed).map(({ meeting_id }) => meeting_id)).size > 1);
  assert.equal(first.action_key, JSON.stringify([first.task, 0]));
  const before = await demoApi.getMeeting(first.meeting_id);
  assert.ok(first.segment_index !== null);
  assert.equal(first.timestamp_s, before.transcript?.segments[first.segment_index]?.start);
  try {
    const saved = await demoApi.toggleMeetingAction(first.meeting_id, first.action_key);
    assert.deepEqual(saved.bookmarks, before.annotations.bookmarks);
    assert.deepEqual(saved.liveMarkers, before.annotations.liveMarkers);
    assert.ok(saved.completedActions.includes(first.action_key));
    assert.deepEqual(await demoApi.getAnnotations(first.meeting_id), saved);
    assert.deepEqual((await demoApi.getMeeting(first.meeting_id)).annotations, saved);
    const updated = (await demoApi.listActionItems()).find(({ meeting_id, action_key }) =>
      meeting_id === first.meeting_id && action_key === first.action_key);
    assert.deepEqual(updated, { ...first, completed: true });
  } finally {
    await demoApi.saveAnnotations(first.meeting_id, before.annotations);
  }
  assert.deepEqual(await demoApi.listActionItems(), items);
});

test("preview split and merge persist the transcript and remap evidence", async () => {
  const id = "preview-product-sync";
  const before = await demoApi.editSegmentText(id, 3, "é🦀  京都");
  assert.ok(before.transcript && before.notes);
  const original = before.transcript.segments[3];
  const bookmark = before.annotations.bookmarks.find(({ segmentIndex }) => segmentIndex === 3);
  assert.ok(bookmark);

  await assert.rejects(demoApi.splitSegment(id, 3, 0));
  const split = await demoApi.splitSegment(id, 3, 3);
  assert.ok(split.transcript && split.notes);
  const [first, second] = split.transcript.segments.slice(3, 5);
  assert.equal(split.transcript.segments.length, before.transcript.segments.length + 1);
  assert.deepEqual([first.text, second.text], ["é🦀", "京都"]);
  assert.equal(first.end, (original.start + original.end) / 2);
  assert.equal(second.start, first.end);
  assert.deepEqual(split.annotations.bookmarks.map(({ segmentIndex }) => segmentIndex), [3, 6, 9]);
  assert.deepEqual(split.notes.notes.decision_sources, [[3], [7, 8]]);
  assert.deepEqual(split.notes.notes.action_items[0].sources, [9]);
  assert.deepEqual(split.notes.notes.topics[0].sources, [3, 35]);
  assert.equal(split.notes.outdated, true);
  assert.ok((await demoApi.listActionItems()).every(({ meeting_id }) => meeting_id !== id));

  await demoApi.saveAnnotations(id, {
    ...split.annotations,
    bookmarks: [...split.annotations.bookmarks, { ...bookmark, note: "Second note", segmentIndex: 4, start: second.start }],
  });
  await demoApi.saveNotes(id, { ...split.notes.notes, decision_sources: [[4, 3, 4], [8, 7]] });
  const merged = await demoApi.mergeSegment(id, 3);
  assert.ok(merged.transcript && merged.notes);
  assert.equal(merged.transcript.segments.length, before.transcript.segments.length);
  assert.equal(merged.transcript.segments[3].text, "é🦀 京都");
  assert.deepEqual(merged.notes.notes.decision_sources, [[3], [6, 7]]);
  assert.deepEqual(merged.annotations.bookmarks.map(({ segmentIndex }) => segmentIndex), [3, 5, 8]);
  assert.deepEqual(merged.annotations.bookmarks[0], { ...bookmark, note: "Second note" });
  assert.deepEqual(await demoApi.getMeeting(id), merged);
});

test("preview retries a failed clip with optional hint terms and requires audio", async () => {
  const id = "preview-support";
  const before = await demoApi.editSegmentText(id, 0, FAILED_CLIP_TEXT, true);
  assert.equal(before.transcript?.segments[0].failed, true);
  const retried = await demoApi.retrySegment(id, 0, " Dina, \n API , ");
  assert.deepEqual(retried.transcript?.segments[0], {
    ...before.transcript?.segments[0], text: "The team discussed Dina, API.", failed: false,
  });
  assert.deepEqual(retried.annotations, before.annotations);
  assert.deepEqual(retried.notes?.notes, before.notes?.notes);
  assert.equal(retried.notes?.outdated, true);
  assert.equal((await demoApi.retrySegment(id, 0, null)).transcript?.segments[0].text, "The team continued the discussion.");
  await demoApi.deleteAudio(id);
  await assert.rejects(demoApi.retrySegment(id, 0, null), /audio was deleted/);
  await assert.rejects(demoApi.transcribe(id, null), /audio was deleted/);
});

test("every selectable note template generates and saves distinct notes in preview", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const id = "preview-product-sync";
  const expected = {
    general: ["General", "Pilot scope"],
    standup: ["Standup", "Progress / Done"],
    one_on_one: ["1:1", "Wins & Progress"],
    client_discovery: ["Client discovery", "Client Goals & Pain Points"],
    tech_review: ["Tech review", "Problem & Context"],
    executive_brief: ["Executive brief", "Pilot scope"],
  } satisfies Record<NoteTemplate, [string, string]>;
  const summaries = new Set<string>();
  assert.deepEqual(Object.keys(S.noteTemplates), Object.keys(expected));
  assert.equal(isNoteTemplate("constructor"), false);
  for (const [value, label] of Object.entries(S.noteTemplates)) {
    assert.ok(isNoteTemplate(value));
    const [expectedLabel, firstTopic] = expected[value];
    assert.equal(label, expectedLabel);
    const pending = demoApi.generateNotes(id, "en", value, null, "replace", "OpenAI");
    assert.equal((await demoApi.getMeeting(id)).notes_busy, true);
    t.mock.timers.tick(1300);
    const stored = await pending;
    assert.equal(stored.notes.template, value);
    assert.equal(stored.notes.topics[0]?.title, firstTopic);
    assert.equal(stored.notes.decision_sources.length, stored.notes.decisions.length);
    assert.deepEqual((await demoApi.getMeeting(id)).notes, stored);
    summaries.add(stored.notes.summary);
  }
  assert.equal(summaries.size, Object.keys(expected).length);
});

test("preview notes save per-meeting focus, simulate shielding, and clear on regeneration", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const original = await demoApi.getSettings();
  t.after(() => demoApi.saveSettings(original));
  await demoApi.saveSettings({
    ...original,
    redact_pii_for_cloud: true, redaction_terms: ["Project Layar"],
  });
  const id = "preview-product-sync";
  const originalOther = (await demoApi.getMeeting("preview-support")).notes;
  const pending = demoApi.generateNotes(id, "en", "standup", "  Project Layar\n reviewer@example.net  ", "replace", "OpenAI");
  t.mock.timers.tick(1300);
  const stored = await pending;
  assert.equal(stored.focus, "Project Layar reviewer@example.net");
  assert.ok(stored.notes.summary.includes(S.savedNotesFocus(stored.focus)));
  assert.equal(stored.redacted_items, 5);
  assert.deepEqual((await demoApi.getMeeting("preview-support")).notes, originalOther);
  assert.deepEqual((await demoApi.getMeeting(id)).notes, stored);
  assert.equal((await demoApi.saveNotes(id, stored.notes)).focus, stored.focus);

  const clearing = demoApi.generateNotes(id, "en", "standup", "  ", "replace", "OpenAI");
  t.mock.timers.tick(1300);
  const cleared = await clearing;
  assert.equal(cleared.focus, null);
  assert.equal(cleared.redacted_items, 3);
  assert.doesNotMatch(cleared.notes.summary, /Project Layar/);
});
