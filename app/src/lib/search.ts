import type { AnnotationTag, Meta, SearchHit, Segment } from "../api";
import { createLatestRequest } from "./latestRequest.ts";

const normalize = (text: string) => text.normalize().toLowerCase();
export const foldSearchText = (text: string) => Array.from(text, (char) => char.toLowerCase()).join("");

export interface SearchJump {
  hit: Pick<SearchHit, "meeting_id" | "kind" | "timestamp_s" | "segment_index">;
  sequence: number;
}

export function parseMeetingQuery(query: string) {
  const tokens: string[] = [];
  const tags: AnnotationTag[] = [];
  for (const token of foldSearchText(query).split(/\s+/u).filter(Boolean)) {
    switch (token) {
      case "#key": tags.push("key"); break;
      case "#decision": tags.push("decision"); break;
      case "#action": tags.push("action"); break;
      case "#question": tags.push("question"); break;
      default: tokens.push(token);
    }
  }
  return { tokens, tags };
}

export function highlightSnippet(text: string, tokens: readonly string[]) {
  const chars = Array.from(text);
  const offsets: number[] = [];
  const folded = chars.map((char, index) => {
    const lower = char.toLowerCase();
    for (let i = 0; i < lower.length; i++) offsets.push(index);
    return lower;
  }).join("");
  const matches = new Uint8Array(chars.length);
  for (const token of tokens) {
    if (!token) continue;
    for (let start = folded.indexOf(token); start >= 0; start = folded.indexOf(token, start + token.length)) {
      matches.fill(1, offsets[start], offsets[start + token.length - 1] + 1);
    }
  }
  const pieces: { text: string; match: boolean }[] = [];
  chars.forEach((char, index) => {
    const match = Boolean(matches[index]);
    const previous = pieces.at(-1);
    if (previous?.match === match) previous.text += char;
    else pieces.push({ text: char, match });
  });
  return pieces;
}

export type MeetingSearchResult =
  | { kind: "matches"; hits: SearchHit[] }
  | { kind: "failed" };

export function createMeetingSearch(search: (query: string) => Promise<SearchHit[]>) {
  const latest = createLatestRequest();
  return {
    run(query: string, publish: (result: MeetingSearchResult) => void) {
      const current = latest.start();
      const timer = setTimeout(() => {
        void search(query).then(
          (hits) => { if (current()) publish({ kind: "matches", hits }); },
          () => { if (current()) publish({ kind: "failed" }); },
        );
      }, 200);
      return () => {
        clearTimeout(timer);
        if (current()) latest.invalidate();
      };
    },
    invalidate: latest.invalidate,
  };
}

export function filterMeetings<T extends Pick<Meta, "title" | "speaker_names">>(meetings: T[], query: string): T[] {
  const { tokens, tags } = parseMeetingQuery(normalize(query));
  if (tags.length) return [];
  if (!tokens.length) return meetings;
  return meetings.filter((meeting) =>
    [meeting.title, ...Object.values(meeting.speaker_names)].some((text) => {
      const folded = normalize(text);
      return tokens.every((token) => folded.includes(token));
    }),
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
