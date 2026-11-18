import type { ReactNode } from "react";

const FILLED = { fill: "currentColor", stroke: "none" };

const SHAPES = {
  record: <circle cx="8" cy="8" r="4.5" {...FILLED} />,
  stop: <rect x="3" y="3" width="10" height="10" rx="2" {...FILLED} />,
  play: <path d="M5 3v10l8-5z" {...FILLED} />,
  pause: (
    <>
      <rect x="4" y="3" width="2.8" height="10" rx="1" {...FILLED} />
      <rect x="9.2" y="3" width="2.8" height="10" rx="1" {...FILLED} />
    </>
  ),
  import: <path d="M8 2v8m0 0L5 7m3 3 3-3M3 11v2h10v-2" />,
  export: <path d="M8 10V2m0 0L5 5m3-3 3 3M3 9v4h10V9" />,
  more: (
    <>
      <circle cx="3.5" cy="8" r="1.3" {...FILLED} />
      <circle cx="8" cy="8" r="1.3" {...FILLED} />
      <circle cx="12.5" cy="8" r="1.3" {...FILLED} />
    </>
  ),
  settings: (
    <>
      <path d="M2 4.5h6m4 0h2M2 11.5h2m4 0h6" />
      <circle cx="10" cy="4.5" r="1.8" />
      <circle cx="6" cy="11.5" r="1.8" />
    </>
  ),
  regenerate: <path d="M13 8a5 5 0 1 1-1.6-3.7M13 2.5v3h-3" />,
} satisfies Record<string, ReactNode>;

export type IconName = keyof typeof SHAPES;

/** Decorative stroke icon; the button around it carries the text or `aria-label`. */
export function Icon({ name, size = 16 }: { name: IconName; size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {SHAPES[name]}
    </svg>
  );
}
