import type { Notes, Segment, Speaker } from "../api";
import { formatTimestamp } from "../format.ts";
import { S } from "../strings.ts";

export function notesToMarkdown(notes: Notes): string {
  const h = S.notesHeadings[notes.lang];
  let out = `## ${h.summary}\n\n${notes.summary.trim()}\n`;
  if (notes.decisions.length > 0) {
    out += `\n## ${h.decisions}\n\n`;
    for (const decision of notes.decisions) out += `- ${decision}\n`;
  }
  if (notes.action_items.length > 0) {
    out += `\n## ${h.actions}\n\n`;
    for (const action of notes.action_items) {
      const whoWhen = [action.assignee, action.due].filter((part) => part !== null);
      const details = whoWhen.length > 0 ? ` — ${whoWhen.join(", ")}` : "";
      out += `- ${action.task}${details}\n`;
    }
  }
  if (notes.topics.length > 0) {
    out += `\n## ${h.topics}\n`;
    for (const topic of notes.topics) {
      out += `\n### ${topic.title}\n\n`;
      for (const point of topic.points) out += `- ${point}\n`;
    }
  }
  return out;
}

export function transcriptToMarkdown({ title, segments, speakers }: {
  title: string;
  segments: readonly Segment[];
  speakers: readonly Speaker[];
}): string {
  const names = new Map(speakers.map((speaker) => [speaker.label, speaker.name]));
  let out = `# ${title}\n\n`;
  let previous: string | undefined;
  for (const segment of segments) {
    const name = names.get(segment.speaker) ?? segment.speaker;
    if (name !== previous) {
      if (previous !== undefined) out += "\n\n";
      out += `**${name}** [${formatTimestamp(segment.start)}]\n\n`;
      previous = name;
    } else {
      out += " ";
    }
    out += segment.text.trim();
  }
  return segments.length === 0 ? out : `${out}\n`;
}

export async function copyMarkdown(
  text: string,
  clipboard: Pick<Clipboard, "writeText"> | undefined = globalThis.navigator?.clipboard,
): Promise<void> {
  if (!clipboard) throw new Error(S.copyFailed);
  await clipboard.writeText(text);
}
