import assert from "node:assert/strict";
import test from "node:test";
import type { Notes } from "../api.ts";
import { copyMarkdown, notesToMarkdown, transcriptToMarkdown } from "./markdown.ts";

test("notes Markdown uses the export headings, bullets, spacing and optional action details", () => {
  const notes: Notes = {
    lang: "en",
    template: "tech_review",
    summary: "  Agreed on the rollout.  ",
    decisions: ["Ship in December"],
    decision_sources: [[]],
    action_items: [
      { task: "Update the tracker", assignee: "Budi", due: "Friday", sources: [] },
      { task: "Send the notes", assignee: null, due: "Today", sources: [] },
      { task: "Book the room", assignee: null, due: null, sources: [] },
    ],
    topics: [{ title: "Rollout", points: ["Invite support", "Check capacity"], sources: [] }, { title: "Schedule", points: [], sources: [] }],
  };
  assert.equal(notesToMarkdown(notes), [
    "## Summary", "", "Agreed on the rollout.", "", "## Decisions", "", "- Ship in December", "",
    "## Action items", "", "- Update the tracker — Budi, Friday", "- Send the notes — Today", "- Book the room", "",
    "## Topics", "", "### Rollout", "", "- Invite support", "- Check capacity", "", "### Schedule", "", "",
  ].join("\n"));
  assert.equal(notesToMarkdown({ lang: "id", template: "general", summary: " Selesai ", decisions: [], decision_sources: [], action_items: [], topics: [] }), "## Ringkasan\n\nSelesai\n");
});

test("transcript Markdown matches a transcript-only export and groups by displayed name", () => {
  const speakers = [
    { label: "spk0", name: "Budi" }, { label: "spk1", name: "Budi" }, { label: "spk2", name: "Speaker 3" },
  ];
  const segments = [
    { speaker: "spk0", start: 0.6, end: 2, text: "  Hello!  " },
    { speaker: "spk1", start: 2, end: 3, text: "Next." },
    { speaker: "spk2", start: 3661, end: 3662, text: "[not transcribed]", failed: true },
    { speaker: "spk0", start: 3662, end: 3663, text: "Back." },
  ];
  assert.equal(transcriptToMarkdown({ title: "Planning", segments, speakers }),
    "# Planning\n\n**Budi** [00:00]\n\nHello! Next.\n\n**Speaker 3** [1:01:01]\n\n[not transcribed]\n\n**Budi** [1:01:02]\n\nBack.\n");
  assert.equal(transcriptToMarkdown({ title: "Planning", segments: [], speakers }), "# Planning\n\n");
});

test("clipboard receives the Markdown unchanged and failures reach the caller", async () => {
  let written = "";
  await copyMarkdown("## Summary\n\nHello\n", { async writeText(text) { written = text; } });
  assert.equal(written, "## Summary\n\nHello\n");
  await assert.rejects(copyMarkdown("text", { async writeText() { throw new Error("denied"); } }), /denied/);
});
