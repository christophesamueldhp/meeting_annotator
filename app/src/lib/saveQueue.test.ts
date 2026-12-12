import assert from "node:assert/strict";
import { test } from "node:test";
import { createSaveQueue } from "./saveQueue.ts";

test("notes saves run in edit order even when the first write fails", async () => {
  const queue = createSaveQueue();
  const gate = Promise.withResolvers<void>();
  const events: string[] = [];
  const first = queue.enqueue("meeting", async () => {
    events.push("summary started");
    await gate.promise;
    events.push("summary failed");
    throw new Error("disk full");
  });
  const second = queue.enqueue("meeting", async () => {
    events.push("decision saved");
    return "saved";
  });
  await Promise.resolve();
  assert.deepEqual(events, ["summary started"]);
  gate.resolve();
  await assert.rejects(first, /disk full/);
  assert.equal(await second, "saved");
  await queue.settled("meeting");
  assert.deepEqual(events, ["summary started", "summary failed", "decision saved"]);
});

test("reopening a meeting waits for its notes without blocking another meeting", async () => {
  const queue = createSaveQueue();
  const gate = Promise.withResolvers<void>();
  let stored = "old notes";
  const first = queue.enqueue("A", async () => {
    await gate.promise;
    stored = "edited notes";
  });
  let loaded = "";
  const reopen = queue.settled("A").then(() => { loaded = stored; });
  await queue.enqueue("B", async () => {});
  assert.equal(loaded, "");
  gate.resolve();
  await Promise.all([first, reopen]);
  assert.equal(loaded, "edited notes");
});
