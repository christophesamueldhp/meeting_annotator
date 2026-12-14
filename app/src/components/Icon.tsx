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
  up: <path d="m4 10 4-4 4 4" />,
  down: <path d="m4 6 4 4 4-4" />,
  left: <path d="m10 4-4 4 4 4" />,
  right: <path d="m6 4 4 4-4 4" />,
  arrow: <path d="M2.5 8h10m-4-4 4 4-4 4" />,
  close: <path d="m4 4 8 8m0-8-8 8" />,
  miniHud: <path d="M2 3h12v10H2zM8 8h6v5H8z" />,
  expand: <path d="M9.5 2.5h4v4m0-4L9 7M6.5 13.5h-4v-4m0 4L7 9" />,
  audio: <path d="M2.5 5.5H5L8 3v10l-3-2.5H2.5zm8 .5a3 3 0 0 1 0 4m2-6a5.7 5.7 0 0 1 0 8" />,
  search: <path d="M11 11l2.5 2.5M12 7a5 5 0 1 1-10 0 5 5 0 0 1 10 0Z" />,
  mark: <path d="M4 14V3a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v11l-4-3-4 3Z" />,
  flag: <path d="M4 14V2m0 1c3-2 5 2 9 0v7c-4 2-6-2-9 0" />,
  back: <path d="M2 4v4h4m-4 0a6 6 0 1 1 2 4.5" />,
  forward: <path d="M14 4v4h-4m4 0a6 6 0 1 0-2 4.5" />,
  follow: <path d="M3 3h10M3 7h7M3 11h5m2.5-.5 1.5 1.5 2.5-3" />,
  edit: <path d="m3 10 7.5-7.5 3 3L6 13H3v-3Zm6-6 3 3" />,
  help: <path d="M14 8A6 6 0 1 1 2 8a6 6 0 0 1 12 0ZM6.3 6.5a1.7 1.7 0 1 1 2.9 1.2C8.7 8.1 8 8.5 8 9m0 2h0" />,
  mic: <path d="M6 3.5a2 2 0 0 1 4 0V8a2 2 0 0 1-4 0V3.5ZM4 8a4 4 0 0 0 8 0m-4 4v2m-2 0h4" />,
  online: <path d="M2 3.5h8.5v9H2zM10.5 6.5l3.5-2v7l-3.5-2" />,
  lanes: <path d="M2.5 4h3m3 0h5M2.5 8h6m3 0h2M2.5 12h2m3 0h6" />,
  copy: <path d="M5.5 5.5h8v8h-8zM10.5 2.5h-8v8" />,
  alert: <path d="M8 2.5 14 13H2L8 2.5Zm0 4v2.5m0 2h0" />,
  check: <path d="m3.5 8 3 3L13 4.5" />,
  calendar: <path d="M3 4h10v10H3zM5.5 2v4m5-4v4M3 7h10" />,
  people: <path d="M9 5a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0ZM2 13v-1a3.5 3.5 0 0 1 3.5-3.5h2A3.5 3.5 0 0 1 11 12v1m0-10.4a2.5 2.5 0 0 1 0 4.8m1 1.5a3.5 3.5 0 0 1 2 3.1v1" />,
  clock: <path d="M14 8A6 6 0 1 1 2 8a6 6 0 0 1 12 0ZM8 4.5V8l2 1.5" />,
  sun: <path d="M8 2v1.5M8 12.5V14M2 8h1.5M12.5 8H14M3.8 3.8l1 1m6.4 6.4 1 1m0-8.4-1 1m-6.4 6.4-1 1M10.5 8a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0Z" />,
  moon: <path d="M12.8 10.1A5.2 5.2 0 0 1 5.9 3.2a5.5 5.5 0 1 0 6.9 6.9Z" />,
} satisfies Record<string, ReactNode>;

export type IconName = keyof typeof SHAPES;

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
