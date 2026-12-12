import assert from "node:assert/strict";
import test from "node:test";
import { filterMeetings, stepMatch, transcriptMatches } from "./search.ts";

test("filters meetings by title or a renamed speaker in library order", () => {
  const title = { title: "Ceiba planning", speaker_names: { spk0: "Budi" } };
  const speaker = { title: "Weekly review", speaker_names: { spk1: "José Ceiba" } };
  const other = { title: "Roadmap", speaker_names: {} };
  const meetings = [title, speaker, other];
  assert.deepEqual(filterMeetings(meetings, " CeIbA "), [title, speaker]);
  assert.deepEqual(filterMeetings(meetings, "jose\u0301"), [speaker]);
  assert.deepEqual(filterMeetings(meetings, "spk0"), []);
  assert.equal(filterMeetings(meetings, "  "), meetings);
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
