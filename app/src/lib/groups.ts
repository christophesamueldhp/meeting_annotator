import { formatDate } from "../format.ts";
import { S } from "../strings.ts";

export interface Group<T> {
  label: string;
  items: T[];
}

const DAY_MS = 86_400_000;
const WEEK_DAYS = 7;

const dayStart = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
const pad = (n: number) => String(n).padStart(2, "0");

/** Whole local days between the meeting and `now` (rounded, so daylight-saving shifts don't matter). */
function daysAgo(createdAt: number, now: Date): number {
  return Math.round((dayStart(now) - dayStart(new Date(createdAt * 1000))) / DAY_MS);
}

function groupLabel(createdAt: number, now: Date): string {
  const days = daysAgo(createdAt, now);
  if (days <= 0) return S.today;
  if (days === 1) return S.yesterday;
  if (days < WEEK_DAYS) return S.previousWeek;
  return new Date(createdAt * 1000).toLocaleDateString("en-GB", { month: "long", year: "numeric" });
}

/** Meetings (newest first) under day and month headings. */
export function groupMeetings<T extends { created_at: number }>(metas: T[], now: Date): Group<T>[] {
  const groups: Group<T>[] = [];
  for (const meta of metas) {
    const label = groupLabel(meta.created_at, now);
    const last = groups[groups.length - 1];
    if (last && last.label === label) last.items.push(meta);
    else groups.push({ label, items: [meta] });
  }
  return groups;
}

/** Time of day for today and yesterday, else the date. */
export function timeLabel(createdAt: number, now: Date): string {
  if (daysAgo(createdAt, now) > 1) return formatDate(createdAt);
  const d = new Date(createdAt * 1000);
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
}
