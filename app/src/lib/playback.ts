export const PLAYBACK_RATES = [1, 1.25, 1.5, 2] as const;
export type PlaybackRate = (typeof PLAYBACK_RATES)[number];

export function playbackRate(value: number): PlaybackRate | undefined {
  return PLAYBACK_RATES.find((rate) => rate === value);
}

type PlaybackKeys = Pick<KeyboardEvent, "key" | "metaKey" | "ctrlKey" | "altKey" | "shiftKey" | "repeat" | "defaultPrevented" | "isComposing">;

export function transcriptShortcut(event: PlaybackKeys, blocked: boolean): "search" | "play-pause" | undefined {
  if (event.defaultPrevented || event.isComposing || event.altKey || event.shiftKey) return;
  if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "f") return "search";
  if (event.key === " " && !event.repeat && !event.metaKey && !event.ctrlKey && !blocked) return "play-pause";
}
