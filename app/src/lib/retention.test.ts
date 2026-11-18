import { test } from "node:test";
import assert from "node:assert/strict";
import { daysUntilAudioDeletion } from "./retention.ts";

const DAY = 86_400;
const DUE = 1_800_000_000;

test("a started day counts as a whole day", () => {
  assert.equal(daysUntilAudioDeletion(DUE, DUE - 30 * DAY), 30);
  assert.equal(daysUntilAudioDeletion(DUE, DUE - 30 * DAY + 1), 30);
  assert.equal(daysUntilAudioDeletion(DUE, DUE - 29 * DAY), 29);
  assert.equal(daysUntilAudioDeletion(DUE, DUE - DAY + 1), 1);
});

test("nothing is left once the date has passed", () => {
  assert.equal(daysUntilAudioDeletion(DUE, DUE), 0);
  assert.equal(daysUntilAudioDeletion(DUE, DUE + 40 * DAY), 0);
});
