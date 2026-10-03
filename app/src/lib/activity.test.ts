import { test } from "node:test";
import assert from "node:assert/strict";
import { activitySpans, addSample, litBars } from "./activity.ts";

test("samples keep the loudest value per whole second, without mutating", () => {
  const first = addSample([], 2.4, 0.05);
  assert.deepEqual(first, [0, 0, 0.05]);
  assert.deepEqual(addSample(first, 2.9, 0.01), [0, 0, 0.05]);
  assert.deepEqual(first, [0, 0, 0.05]);
  assert.deepEqual(addSample([], -1, 0.5), []);
});

test("a sample that changes nothing returns the same array", () => {
  const b = [0, 0.05];
  assert.equal(addSample(b, 1.2, 0.01), b);
  assert.notEqual(addSample(b, 1.2, 0.5), b);
  assert.notEqual(addSample(b, 2.5, 0), b);
});

test("active seconds merge into spans over the elapsed time", () => {
  assert.deepEqual(activitySpans([0.05, 0.05, 0, 0.03], 4), [
    { left: 0, width: 50 },
    { left: 75, width: 25 },
  ]);
});

test("the running second is clipped to the elapsed time", () => {
  assert.deepEqual(activitySpans([0.05, 0.05], 1.5), [{ left: 0, width: 100 }]);
  assert.deepEqual(activitySpans([0, 0, 0.05], 2), []);
  assert.deepEqual(activitySpans([0.05], 0), []);
});

test("signal bars follow the old meter scale", () => {
  assert.equal(litBars(0), 0);
  assert.equal(litBars(0.1), 2);
  assert.equal(litBars(0.5), 5);
});
