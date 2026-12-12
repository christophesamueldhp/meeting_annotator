import assert from "node:assert/strict";
import { test } from "node:test";
import { createLatestRequest } from "./latestRequest.ts";

test("an older meeting request cannot replace the result of the notes-done refresh", async () => {
  const requests = createLatestRequest();
  const old = Promise.withResolvers<string>();
  const latest = Promise.withResolvers<string>();
  let shown = "";
  function load(result: Promise<string>) {
    const isCurrent = requests.start();
    return result.then((value) => {
      if (isCurrent()) shown = value;
    });
  }
  const first = load(old.promise);
  const second = load(latest.promise);
  latest.resolve("updated notes");
  await second;
  old.resolve("earlier notes");
  await first;
  assert.equal(shown, "updated notes");
});

test("unmounting makes a pending meeting request stale", () => {
  const requests = createLatestRequest();
  const isCurrent = requests.start();
  requests.invalidate();
  assert.equal(isCurrent(), false);
  assert.equal(requests.start()(), true);
});
