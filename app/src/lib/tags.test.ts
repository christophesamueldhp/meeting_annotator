import assert from "node:assert/strict";
import test from "node:test";
import { libraryTags, matchesMeetingTags, normalizeTags } from "./tags.ts";

test("normalizes, deduplicates, and caps tags in input order", () => {
  const result = normalizeTags([" # Product\tSync ", "product-sync", " # # ", "###Équipe", "Å".repeat(40),
    ...Array.from({ length: 15 }, (_, index) => `tag-${index}`)]);
  assert.deepEqual(result, ["product-sync", "équipe", "å".repeat(32),
    ...Array.from({ length: 9 }, (_, index) => `tag-${index}`)]);
  assert.deepEqual(normalizeTags(result), result);
  assert.deepEqual(normalizeTags(["🦀".repeat(33)]), ["🦀".repeat(32)]);
});

test("lists distinct library tags and matches whole tags case-insensitively", () => {
  assert.deepEqual(libraryTags([{ tags: ["product", "standup"] }, { tags: ["client", "product"] }]),
    ["client", "product", "standup"]);
  assert.equal(matchesMeetingTags(["Équipe", "standup"], ["équipe", "standup"]), true);
  assert.equal(matchesMeetingTags(["standup-weekly"], ["standup"]), false);
});
