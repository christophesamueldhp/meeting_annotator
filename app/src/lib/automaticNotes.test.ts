import assert from "node:assert/strict";
import test from "node:test";
import { automaticNotes, generateAfterFlush } from "./automaticNotes.ts";
import { consentText } from "./consent.ts";
import { createAnnotationStore, EMPTY_ANNOTATIONS, setScratchpad } from "./annotations.ts";
import { createSaveQueue } from "./saveQueue.ts";

const enabled = { automatic_notes: true, asr_lang: "en" } as const;
const ready = { id: "new", status: "ready" } as const;

test("automatic notes disclose the separate cloud destination even with local ASR", () => {
  const text = consentText({ provider: "Local" }, "OpenRouter");
  assert.match(text, /automatically sends the transcript, scratchpad, live markers and bookmarks to OpenRouter/);
  assert.match(text, /cross-border transfer/);
});

test("only the first successful pass of a confirmed recording can trigger notes", () => {
  const jobs = automaticNotes();
  assert.equal(jobs.take(ready, enabled), null);
  jobs.record(ready.id, null);
  assert.equal(jobs.take(ready, enabled), null);
  for (const status of ["failed", "cancelled", "recovered"] as const) {
    jobs.record(ready.id, "OpenAI");
    assert.equal(jobs.take({ ...ready, status }, enabled), null);
    assert.equal(jobs.take(ready, enabled), null);
  }
  jobs.record(ready.id, "OpenAI");
  assert.equal(jobs.take(ready, { ...enabled, automatic_notes: false }), null);
  assert.equal(jobs.take(ready, enabled), null);
  jobs.record(ready.id, "OpenAI");
  assert.equal(jobs.take({ ...ready, status: "transcribing" }, enabled), null);
  assert.deepEqual(jobs.take(ready, enabled), { id: ready.id, consent: "OpenAI", lang: "en" });
  assert.equal(jobs.take(ready, enabled), null);
});

test("generation waits for saved edits and flushes the latest scratchpad without replacing it", async () => {
  const order: string[] = [];
  const saves = createSaveQueue();
  const annotations = createAnnotationStore(async (_, data) => {
    order.push(data.scratchpad);
    return data;
  });
  annotations.open("new", EMPTY_ANNOTATIONS);
  annotations.edit("new", (data) => setScratchpad(data, "My view"));
  void saves.enqueue("new", async () => { order.push("edit"); });
  const request = { id: "new", consent: "OpenAI", lang: "en" } as const;
  await generateAfterFlush(request, saves, annotations, async (...args) => {
    assert.deepEqual(args, ["new", "en", "general", null, "automatic", "OpenAI"]);
    order.push("generate");
  });
  assert.deepEqual(order, ["edit", "My view", "generate"]);
  assert.equal(annotations.get("new")?.scratchpad, "My view");
  await assert.rejects(generateAfterFlush(request, saves, {
    flush: async () => { throw new Error("save failed"); },
  }, async () => assert.fail("must not send")), /save failed/);
});

test("a preview recording produces one saved set of notes after transcription", async (t) => {
  const { demoApi, demoEvents } = await import("./devPreview.ts");
  t.mock.timers.enable({ apis: ["setInterval", "setTimeout"] });
  const jobs = automaticNotes();
  const annotations = createAnnotationStore(demoApi.saveAnnotations);
  const { meta } = await demoApi.startRecording("Notes test", "in-person", true);
  jobs.record(meta.id, await demoApi.notesDestination());
  annotations.open(meta.id, EMPTY_ANNOTATIONS);
  const started = Promise.withResolvers<void>();
  const runs: Promise<void>[] = [];
  const unsubscribe = await demoEvents.meetingUpdated((update) => {
    const request = jobs.take(update, enabled);
    if (request) runs.push(generateAfterFlush(request, createSaveQueue(), annotations, (...args) => {
      started.resolve();
      return demoApi.generateNotes(...args);
    }));
  });
  t.after(unsubscribe);
  await demoApi.stopRecording(null);
  annotations.edit(meta.id, (data) => setScratchpad(data, "Keep this private view separate"));
  t.mock.timers.tick(6000);
  assert.equal(runs.length, 1);
  await started.promise;
  assert.equal((await demoApi.getMeeting(meta.id)).notes_busy, true);
  t.mock.timers.tick(1300);
  await Promise.all(runs);
  const saved = await demoApi.getMeeting(meta.id);
  assert.equal(saved.notes?.notes.template, "general");
  assert.equal(saved.annotations.scratchpad, "Keep this private view separate");
});
