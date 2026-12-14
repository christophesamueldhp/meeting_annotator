import assert from "node:assert/strict";
import test from "node:test";
import { formatClock } from "../format.ts";
import { addLiveMarker, appendScratchpadTimestamp, EMPTY_ANNOTATIONS } from "./annotations.ts";
import { activeElapsed, recordingClock } from "./recordingClock.ts";

test("the recording clock uses the confirmed active time across multiple pauses", () => {
  const started = recordingClock({ paused: false, elapsed_s: 0.25 }, 1_000);
  assert.equal(activeElapsed(started, 4_000), 3.25);

  const paused = recordingClock({ paused: true, elapsed_s: 3.5 }, 4_050);
  assert.equal(activeElapsed(paused, 15_050), 3.5);

  const resumed = recordingClock({ paused: false, elapsed_s: 3.5 }, 15_050);
  assert.equal(activeElapsed(resumed, 15_000), 3.5);
  assert.equal(activeElapsed(resumed, 16_800), 5.25);

  const pausedAgain = recordingClock({ paused: true, elapsed_s: 5.27 }, 16_850);
  assert.equal(activeElapsed(pausedAgain, 60_000), 5.27);
  const finalResume = recordingClock({ paused: false, elapsed_s: 5.27 }, 60_000);
  assert.equal(formatClock(activeElapsed(finalResume, 62_000)), "00:00:07");
});

test("markers and scratchpad stamps use the frozen active timestamp", () => {
  const clock = recordingClock({ paused: true, elapsed_s: 72.875 }, 100_000);
  const data = addLiveMarker(EMPTY_ANNOTATIONS, activeElapsed(clock, 120_000), "key", "Paused note");
  const stamped = appendScratchpadTimestamp(data, activeElapsed(clock, 190_000));
  assert.equal(stamped.liveMarkers[0].time, 72.875);
  assert.equal(stamped.scratchpad, "[01:12] ");
  assert.equal(formatClock(activeElapsed(clock, 200_000)), "00:01:12");
});
