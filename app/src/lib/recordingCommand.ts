import type { AnnotationTag } from "../api.ts";

export interface RecordingCommand {
  tag: AnnotationTag;
  label: string;
}

const LINE_BREAK = /[\r\n\v\f\u0085\u2028\u2029]/u;
const COMMAND_LINE = /^\/([A-Za-z]+)(?:\p{White_Space}+([\s\S]*))?$/u;

const COMMAND_TAGS: ReadonlyMap<string, AnnotationTag> = new Map([
  ["action", "action"],
  ["decision", "decision"],
  ["question", "question"],
  ["mark", "key"],
]);

export function parseRecordingCommand(line: string): RecordingCommand | null {
  if (LINE_BREAK.test(line)) return null;
  const match = COMMAND_LINE.exec(line.trim());
  if (!match) return null;
  const tag = COMMAND_TAGS.get(match[1].toLowerCase());
  if (!tag) return null;
  return { tag, label: (match[2] ?? "").trim() };
}
