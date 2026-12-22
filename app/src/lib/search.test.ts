import assert from "node:assert/strict";
import test from "node:test";
import { createMeetingSearch, filterMeetings, highlightSnippet, highlightTranscript, parseMeetingQuery, searchableMeetingsKey, stepMatch, transcriptMatches, type MeetingSearchResult } from "./search.ts";
import type { SearchHit } from "../api.ts";

test("filters meetings by title or a renamed speaker in library order", () => {
  const title = { title: "Ceiba planning", tags: ["standup", "project"], speaker_names: { spk0: "Budi" } };
  const speaker = { title: "Weekly review", tags: ["standup-weekly"], speaker_names: { spk1: "José Ceiba" } };
  const other = { title: "Roadmap", tags: [], speaker_names: {} };
  const meetings = [title, speaker, other];
  assert.deepEqual(filterMeetings(meetings, " CeIbA "), [title, speaker]);
  assert.deepEqual(filterMeetings(meetings, "jose\u0301"), [speaker]);
  assert.deepEqual(filterMeetings(meetings, "spk0"), []);
  assert.equal(filterMeetings(meetings, "  "), meetings);
  assert.deepEqual(filterMeetings(meetings, "tag:#STANDUP"), [title]);
  assert.deepEqual(filterMeetings(meetings, "tag:standup tag:project planning"), [title]);
  assert.deepEqual(filterMeetings(meetings, "project planning"), [title]);
  assert.deepEqual(filterMeetings(meetings, "tag:standup #action"), []);
  assert.deepEqual(filterMeetings(meetings, "tag:standup tag:missing"), []);
  assert.deepEqual(parseMeetingQuery("tag:STANDUP #ACTION next week"), {
    tokens: ["next", "week"], tags: ["action"], meetingTags: ["standup"],
  });
});

test("matches each segment once and treats punctuation literally", () => {
  const segments = [
    { text: "Release (A), release (A)" },
    { text: "Release B" },
    { text: "Check release (A)" },
  ];
  assert.deepEqual(transcriptMatches(segments, " (a) "), [0, 2]);
  assert.deepEqual(transcriptMatches(segments, "."), []);
  assert.deepEqual(transcriptMatches(segments, " "), []);
});

test("match navigation wraps and handles an empty or shortened result set", () => {
  assert.equal(stepMatch(2, 3, 1), 0);
  assert.equal(stepMatch(0, 3, -1), 2);
  assert.equal(stepMatch(9, 3, -1), 1);
  assert.equal(stepMatch(0, 0, -1), 0);
});

test("highlights literal case-insensitive tokens and preserves Unicode characters", () => {
  const { tokens, tags } = parseMeetingQuery(" #DECISION  RéNcAnA (A) 🦀 i ");
  assert.deepEqual(tags, ["decision"]);
  assert.deepEqual(highlightSnippet("…İ RÉNCANA (a) 🦀. <b>", tokens), [
    { text: "…", match: false }, { text: "İ", match: true },
    { text: " ", match: false }, { text: "RÉNCANA", match: true },
    { text: " ", match: false }, { text: "(a)", match: true },
    { text: " ", match: false }, { text: "🦀", match: true },
    { text: ". <b>", match: false },
  ]);
});

test("debounces edits and ignores stale responses and errors", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const requests = new Map<string, { resolve: (hits: SearchHit[]) => void; reject: () => void }>();
  const search = createMeetingSearch((query) => new Promise((resolve, reject) => {
    requests.set(query, { resolve, reject: () => reject(new Error("unavailable")) });
  }));
  const published: MeetingSearchResult[] = [];
  const publish = (result: MeetingSearchResult) => published.push(result);
  search.run("a", publish)();
  search.run("alpha", publish);
  t.mock.timers.tick(200);
  search.run("beta", publish);
  t.mock.timers.tick(200);
  requests.get("beta")?.resolve([]);
  await Promise.resolve();
  requests.get("alpha")?.reject();
  await Promise.resolve();
  assert.deepEqual([...requests.keys()], ["alpha", "beta"]);
  assert.deepEqual(published, [{ kind: "matches", hits: [] }]);

  search.run("clear while loading", publish);
  t.mock.timers.tick(200);
  search.invalidate();
  requests.get("clear while loading")?.resolve([]);
  await Promise.resolve();
  assert.equal(published.length, 1);
});

test("highlights canonical equivalents while preserving the original transcript", () => {
  for (const text of ["before Cafe\u0301 after", "before Café after"]) {
    const query = text.includes("\u0301") ? "CAFÉ" : "CAFE\u0301";
    assert.deepEqual(transcriptMatches([{ text }], query), [0]);
    assert.deepEqual(highlightTranscript(text, query), [
      { text: "before ", match: false },
      { text: text.slice(7, -6), match: true },
      { text: " after", match: false },
    ]);
  }
  assert.deepEqual(highlightTranscript("İ and ΟΣ", "ος"), [
    { text: "İ and ", match: false },
    { text: "ΟΣ", match: true },
  ]);
  assert.deepEqual(highlightTranscript("literal []", "."), [{ text: "literal []", match: false }]);
});

test("searchableMeetingsKey ignores unrelated metadata changes and reflects searchable edits", () => {
  const base = [{
    id: "m1", status: "ready" as const, title: "Sync", tags: ["ops"], created_at: 100,
    speaker_names: { SPEAKER_00: "Dina" }, duration_s: 60,
  }];
  const sameKey = [{ ...base[0], duration_s: 120 }];
  assert.equal(searchableMeetingsKey(base), searchableMeetingsKey(sameKey));
  assert.notEqual(searchableMeetingsKey(base), searchableMeetingsKey([{ ...base[0], title: "Sync 2" }]));
  assert.notEqual(searchableMeetingsKey(base), searchableMeetingsKey([{ ...base[0], status: "failed" as const }]));
  assert.notEqual(searchableMeetingsKey(base), searchableMeetingsKey([{ ...base[0], tags: ["ops", "q4"] }]));
  assert.notEqual(searchableMeetingsKey(base), searchableMeetingsKey([{ ...base[0], speaker_names: { SPEAKER_00: "Rafi" } }]));
});
