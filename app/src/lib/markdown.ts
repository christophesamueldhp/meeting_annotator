import type { Notes, Segment, Speaker } from "../api";
import { formatTimestamp } from "../format.ts";
import { S } from "../strings.ts";
import { noteCitations } from "./noteItems.ts";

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

export function notesToWhatsApp(notes: Notes, { title = "", segments = [] }: {
  title?: string;
  segments?: readonly Segment[];
} = {}): string {
  const h = S.notesHeadings[notes.lang];
  const labels = S.whatsAppActionLabels[notes.lang];
  const citations = (sources: readonly number[]) =>
    noteCitations(sources, segments).map(({ timestamp }) => ` ${timestamp}`).join("");
  const sections: string[] = [];
  const heading = title.trim();
  if (heading) sections.push(`*${heading}*`);
  if (notes.summary.trim()) sections.push(`*${h.summary}*\n${notes.summary.trim()}`);

  function addSection(label: string, bullets: string[]) {
    if (bullets.length > 0) sections.push([`*${label}*`, ...bullets].join("\n"));
  }

  addSection(h.decisions, notes.decisions.map((decision, index) =>
    `- ${decision}${citations(notes.decision_sources[index] ?? [])}`));
  addSection(h.actions, notes.action_items.map((action) => {
    const details = [
      action.assignee?.trim() && `*${labels.assignee}* ${action.assignee.trim()}`,
      action.due?.trim() && `*${labels.due}* ${action.due.trim()}`,
    ].filter(Boolean);
    const whoWhen = details.length > 0 ? ` (${details.join(" · ")})` : "";
    return `- ${action.task}${whoWhen}${citations(action.sources)}`;
  }));
  addSection(h.topics, notes.topics.flatMap((topic) => [
    `- *${topic.title}*${citations(topic.sources)}`,
    ...topic.points.map((point) => `  - ${point}`),
  ]));

  return sections.join("\n\n");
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
