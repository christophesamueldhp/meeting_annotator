import assert from "node:assert/strict";
import test from "node:test";
import { parseRecordingCommand } from "./recordingCommand.ts";

test("parses supported slash commands with optional trimmed labels", () => {
  assert.deepEqual(parseRecordingCommand("/action"), { tag: "action", label: "" });
  assert.deepEqual(parseRecordingCommand("/decision   "), { tag: "decision", label: "" });
  assert.deepEqual(parseRecordingCommand("/question"), { tag: "question", label: "" });
  assert.deepEqual(parseRecordingCommand("/mark"), { tag: "key", label: "" });

  assert.deepEqual(parseRecordingCommand("/action Send follow-up deck"), {
    tag: "action",
    label: "Send follow-up deck",
  });
  assert.deepEqual(parseRecordingCommand("  /decision\tShip on Friday  "), {
    tag: "decision",
    label: "Ship on Friday",
  });
  assert.deepEqual(parseRecordingCommand("/question   What is the rollout budget?  "), {
    tag: "question",
    label: "What is the rollout budget?",
  });
  assert.deepEqual(parseRecordingCommand("/mark   Key pricing concession  "), {
    tag: "key",
    label: "Key pricing concession",
  });
  assert.deepEqual(parseRecordingCommand("/ACTION Follow up"), {
    tag: "action",
    label: "Follow up",
  });
  assert.deepEqual(parseRecordingCommand("/Mark Keep   internal  spacing"), {
    tag: "key",
    label: "Keep   internal  spacing",
  });
});

test("rejects accidental prefixes, unknown commands, and non-command lines", () => {
  for (const line of [
    "",
    "   ",
    "/",
    "//action duplicate slash",
    "/key not a slash command",
    "/act partial prefix",
    "/actions pluralized",
    "/actionable suffix",
    "/action-item hyphenated",
    "/action_item underscored",
    "/action/subpath",
    "/action: colon",
    "/decision, comma",
    "/marketing plan",
    "/questions open",
    "/action日本語",
    "/marké",
    "/mar\u212A kelvin sign",
    "/toString proto",
    "/constructor proto",
    "prefix /action send deck",
    "- /action bulleted",
    "[00:42] /mark timestamped",
    "https://example.com/action",
  ]) {
    assert.equal(parseRecordingCommand(line), null, `expected null for ${JSON.stringify(line)}`);
  }
});

test("rejects multi-line input", () => {
  for (const line of [
    "/action first line\nsecond line",
    "/action trailing newline\n",
    "\n/action leading newline",
    "/mark crlf\r\nsecond line",
    "/decision cr\rsecond line",
    "/question line sep\u2028next",
    "/action para sep\u2029next",
  ]) {
    assert.equal(parseRecordingCommand(line), null, `expected null for ${JSON.stringify(line)}`);
  }
});

test("preserves Unicode text, combining marks, emoji, and ideographic space separators", () => {
  assert.deepEqual(parseRecordingCommand("/action Équipe: envoyer le résumé"), {
    tag: "action",
    label: "Équipe: envoyer le résumé",
  });
  assert.deepEqual(parseRecordingCommand("/decision cafe\u0301 — 日本語メモ 🚀 👨‍👩‍👧‍👦"), {
    tag: "decision",
    label: "cafe\u0301 — 日本語メモ 🚀 👨‍👩‍👧‍👦",
  });
  assert.deepEqual(parseRecordingCommand("/mark\u3000重要なポイント\u3000"), {
    tag: "key",
    label: "重要なポイント",
  });
  assert.deepEqual(parseRecordingCommand("/question مراجعة العقد؟"), {
    tag: "question",
    label: "مراجعة العقد؟",
  });
});
