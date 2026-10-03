import { test } from "node:test";
import assert from "node:assert/strict";
import { groupMeetings, timeLabel } from "./groups.ts";

const at = (y: number, m: number, d: number, h = 12, min = 0) => new Date(y, m, d, h, min).getTime() / 1000;
const now = new Date(2026, 9, 3, 18, 0);

test("meetings group into today, yesterday, previous 7 days, then months", () => {
  const metas = [at(2026, 9, 3, 14, 5), at(2026, 9, 3, 9, 30), at(2026, 9, 2), at(2026, 8, 28), at(2026, 8, 26), at(2026, 7, 30)].map(
    (created_at, i) => ({ id: String(i), created_at }),
  );
  assert.deepEqual(
    groupMeetings(metas, now).map((g) => [g.label, g.items.map((m) => m.id)]),
    [
      ["Today", ["0", "1"]],
      ["Yesterday", ["2"]],
      ["Previous 7 days", ["3"]],
      ["September 2026", ["4"]],
      ["August 2026", ["5"]],
    ],
  );
});

test("time label is the time for today and yesterday, else the date", () => {
  assert.equal(timeLabel(at(2026, 9, 3, 14, 5), now), "14:05");
  assert.equal(timeLabel(at(2026, 9, 2, 9, 30), now), "09:30");
  assert.equal(timeLabel(at(2026, 7, 28), now), "28 Aug");
});
