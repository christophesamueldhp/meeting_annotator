import { test } from "node:test";
import assert from "node:assert/strict";
import { formatDateTime, formatLongDate, formatTime } from "./format.ts";

test("date and time read like 3 Oct, 14:05", () => {
  assert.equal(formatDateTime(new Date(2026, 9, 3, 14, 5).getTime() / 1000), "3 Oct, 14:05");
});

test("time of day has two-digit hours and minutes", () => {
  assert.equal(formatTime(new Date(2026, 9, 3, 9, 5).getTime() / 1000), "09:05");
});

test("a date with its year reads like 3 Oct 2026", () => {
  assert.equal(formatLongDate(new Date(2026, 9, 3, 14, 5).getTime() / 1000), "3 Oct 2026");
});
