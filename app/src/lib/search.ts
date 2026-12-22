import type { AnnotationTag, Meta, SearchHit, Segment } from "../api";
import { createLatestRequest } from "./latestRequest.ts";
import { foldSearchText, matchesMeetingTags } from "./tags.ts";

const normalize = (text: string) => text.normalize().toLowerCase();

export interface SearchJump {
  hit: Pick<SearchHit, "meeting_id" | "kind" | "timestamp_s" | "segment_index">;
  sequence: number;
}

export function parseMeetingQuery(query: string) {
  const tokens: string[] = [];
  const tags: AnnotationTag[] = [];
  const meetingTags: string[] = [];
  for (const token of foldSearchText(query).split(/\p{White_Space}+/u).filter(Boolean)) {
    switch (token) {
      case "#key": tags.push("key"); break;
      case "#decision": tags.push("decision"); break;
      case "#action": tags.push("action"); break;
      case "#question": tags.push("question"); break;
      default: {
        const tag = token.startsWith("tag:") && token.slice(4).replace(/^#+/u, "");
        if (tag) meetingTags.push(tag);
        else tokens.push(token);
      }
    }
  }
  return { tokens, tags, meetingTags };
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

const graphemes = typeof Intl.Segmenter === "function" ? new Intl.Segmenter() : null;

export function highlightTranscript(text: string, query: string): { text: string; match: boolean }[] {
  const term = normalize(query.trim());
  const folded = normalize(text);
  let match = term ? folded.indexOf(term) : -1;
  if (match < 0) return [{ text, match: false }];
  let offset = 0;
  const pieces: { text: string; match: boolean }[] = [];
  const chunks = graphemes?.segment(text) ?? Array.from(text.normalize(), (segment) => ({ segment }));
  for (const { segment } of chunks) {
    const end = offset + normalize(segment).length;
    while (match >= 0 && match + term.length <= offset) match = folded.indexOf(term, match + term.length);
    const marked = match >= 0 && match < end;
    const previous = pieces.at(-1);
    if (previous?.match === marked) previous.text += segment;
    else pieces.push({ text: segment, match: marked });
    offset = end;
  }
  return pieces;
}

export type MeetingSearchResult =
  | { kind: "matches"; hits: SearchHit[] }
  | { kind: "failed" };

export function searchableMeetingsKey(
  meetings: readonly Pick<Meta, "id" | "status" | "title" | "tags" | "created_at" | "speaker_names">[],
): string {
  return meetings
    .map((m) => `${m.id}\0${m.status}\0${m.created_at}\0${m.title}\0${m.tags.join("\x1f")}\0${Object.values(m.speaker_names).join("\x1f")}`)
    .join("\x1e");
}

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

export function filterMeetings<T extends Pick<Meta, "title" | "speaker_names" | "tags">>(meetings: T[], query: string): T[] {
  const { tokens, tags, meetingTags } = parseMeetingQuery(query);
  if (tags.length) return [];
  if (!tokens.length && !meetingTags.length) return meetings;
  const words = tokens.map(normalize);
  return meetings.filter((meeting) =>
    matchesMeetingTags(meeting.tags, meetingTags) &&
    [[meeting.title, ...meeting.tags].join(" "), ...Object.values(meeting.speaker_names)].some((text) => {
      const folded = normalize(text);
      return words.every((token) => folded.includes(token));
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
