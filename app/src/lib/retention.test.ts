import { test } from "node:test";
import assert from "node:assert/strict";
import { daysUntilAudioDeletion } from "./retention.ts";

const DAY = 86_400;
const CREATED = 1_800_000_000;

test("a new meeting has the whole period left", () => {
  assert.equal(daysUntilAudioDeletion(CREATED, 30, CREATED), 30);
});

test("a started day counts as a whole day", () => {
  assert.equal(daysUntilAudioDeletion(CREATED, 30, CREATED + 1), 30);
  assert.equal(daysUntilAudioDeletion(CREATED, 30, CREATED + DAY), 29);
  assert.equal(daysUntilAudioDeletion(CREATED, 7, CREATED + 6 * DAY + 1), 1);
});

test("nothing is left once the period has passed", () => {
  assert.equal(daysUntilAudioDeletion(CREATED, 7, CREATED + 7 * DAY), 0);
  assert.equal(daysUntilAudioDeletion(CREATED, 7, CREATED + 40 * DAY), 0);
});
