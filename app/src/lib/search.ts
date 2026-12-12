import type { Meta, Segment } from "../api";

const normalize = (text: string) => text.normalize().toLowerCase();

export function filterMeetings<T extends Pick<Meta, "title" | "speaker_names">>(meetings: T[], query: string): T[] {
  const term = normalize(query.trim());
  if (!term) return meetings;
  return meetings.filter((meeting) =>
    [meeting.title, ...Object.values(meeting.speaker_names)].some((text) => normalize(text).includes(term)),
  );
}

export function transcriptMatches(segments: readonly Pick<Segment, "text">[], query: string): number[] {
  const term = normalize(query.trim());
  const matches: number[] = [];
  if (!term) return matches;
  segments.forEach((segment, index) => {
    if (normalize(segment.text).includes(term)) matches.push(index);
  });
  return matches;
}

export function stepMatch(position: number, count: number, direction: 1 | -1): number {
  if (count === 0) return 0;
  return (Math.min(position, count - 1) + direction + count) % count;
}
