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

export const SEEK_STEP_S = 5;

export function isEditingTarget(target: EventTarget | null): boolean {
  return target instanceof HTMLElement &&
    (target.isContentEditable || target.closest("input, textarea, select") !== null);
}

export function shortcutTargetBlocked(target: EventTarget | null): boolean {
  return isEditingTarget(target) || target instanceof Element && target.closest("button, summary, a, [role=slider]") !== null;
}

export function annotatorShortcut(event: PlaybackKeys, blocked: boolean): "skip-back" | "skip-forward" | "bookmark" | "toggle-follow" | undefined {
  if (blocked || event.defaultPrevented || event.isComposing || event.altKey || event.shiftKey || event.metaKey || event.ctrlKey) return;
  switch (event.key.toLowerCase()) {
    case "arrowleft":
    case "j":
      return "skip-back";
    case "arrowright":
    case "k":
      return "skip-forward";
    case "b":
      return event.repeat ? undefined : "bookmark";
    case "f":
      return event.repeat ? undefined : "toggle-follow";
  }
}
