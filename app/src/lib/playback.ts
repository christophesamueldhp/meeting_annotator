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

export interface PlaybackStore {
  getTime: () => number;
  setTime: (time: number) => void;
  subscribe: (listener: () => void) => () => void;
}

export function createPlaybackStore(initial = 0): PlaybackStore {
  let time = initial;
  const listeners = new Set<() => void>();
  return {
    getTime: () => time,
    setTime(next: number) {
      if (Object.is(time, next)) return;
      time = next;
      for (const listener of listeners) listener();
    },
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },
  };
}

export function isApplePlatform(
  nav: { platform?: string; userAgent?: string } | undefined = typeof navigator === "undefined" ? undefined : navigator,
): boolean {
  const platform = nav?.platform ?? "";
  const userAgent = nav?.userAgent ?? "";
  return /Mac|iPhone|iPad|iPod/i.test(platform) || /Mac OS X|Macintosh|iPhone|iPad|iPod/i.test(userAgent);
}

export function shortcutLabel(key: string, nav?: { platform?: string; userAgent?: string }): string {
  return isApplePlatform(nav) ? `⌘${key}` : `Ctrl+${key}`;
}

export function isEditingTarget(target: EventTarget | null): boolean {
  return typeof HTMLElement !== "undefined" && target instanceof HTMLElement &&
    (target.isContentEditable || target.closest("input, textarea, select") !== null);
}

export function shortcutTargetBlocked(target: EventTarget | null): boolean {
  return isEditingTarget(target) || (typeof Element !== "undefined" && target instanceof Element &&
    target.closest("button, summary, a, [role=slider], #library, .ask-dock, details[open]") !== null);
}

export function annotatorShortcut(
  event: PlaybackKeys,
  blocked: boolean,
  transcriptVisible = true,
): "skip-back" | "skip-forward" | "bookmark" | "toggle-follow" | undefined {
  if (blocked || event.defaultPrevented || event.isComposing || event.altKey || event.shiftKey || event.metaKey || event.ctrlKey) return;
  switch (event.key.toLowerCase()) {
    case "arrowleft":
      return "skip-back";
    case "j":
      return transcriptVisible ? "skip-back" : undefined;
    case "arrowright":
      return "skip-forward";
    case "k":
      return transcriptVisible ? "skip-forward" : undefined;
    case "b":
      return !transcriptVisible || event.repeat ? undefined : "bookmark";
    case "f":
      return !transcriptVisible || event.repeat ? undefined : "toggle-follow";
  }
}
