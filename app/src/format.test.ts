import { test } from "node:test";
import assert from "node:assert/strict";
import { formatDateTime } from "./format.ts";

test("date and time read like 3 Oct, 14:05", () => {
  assert.equal(formatDateTime(new Date(2026, 9, 3, 14, 5).getTime() / 1000), "3 Oct, 14:05");
});
