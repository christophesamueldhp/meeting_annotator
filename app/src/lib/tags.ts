import type { Meta } from "../api";

export const MAX_MEETING_TAGS = 12;
const MAX_TAG_LENGTH = 32;

export const foldSearchText = (text: string) => Array.from(text, (char) => char.toLowerCase()).join("");

export function normalizeTags(tags: readonly string[]): string[] {
  const normalized = new Set<string>();
  for (const raw of tags) {
    const tag = foldSearchText(raw.replace(/^[#\p{White_Space}]+|\p{White_Space}+$/gu, "")
      .replace(/\p{White_Space}+/gu, "-"));
    if (tag) normalized.add(Array.from(tag).slice(0, MAX_TAG_LENGTH).join(""));
    if (normalized.size === MAX_MEETING_TAGS) break;
  }
  return [...normalized];
}

export function libraryTags(meetings: readonly Pick<Meta, "tags">[]): string[] {
  return [...new Set(meetings.flatMap(({ tags }) => tags))].sort((a, b) => a.localeCompare(b));
}

export function matchesMeetingTags(tags: readonly string[], filters: readonly string[]): boolean {
  return filters.every((filter) => tags.some((tag) => foldSearchText(tag) === filter));
}
