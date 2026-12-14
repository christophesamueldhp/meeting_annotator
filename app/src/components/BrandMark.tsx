export function BrandMark({ size = 24, active = false }: { size?: number; active?: boolean }) {
  return (
    <svg className="brand-mark" data-active={active || undefined} width={size} height={size}
      viewBox="0 0 64 64" aria-hidden="true" focusable="false">
      <g className="brand-wave">
        <rect x="4" y="27" width="7" height="25" rx="3.5" />
        <rect x="15" y="10" width="7" height="34" rx="3.5" />
        <rect x="42" y="10" width="7" height="34" rx="3.5" />
        <rect x="53" y="27" width="7" height="25" rx="3.5" />
      </g>
      <path className="brand-bookmark" d="M29 21h6a3 3 0 0 1 3 3v27l-6-8-6 8V24a3 3 0 0 1 3-3Z" />
    </svg>
  );
}
