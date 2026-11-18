const pad = (n: number) => String(n).padStart(2, "0");

export function formatTimestamp(seconds: number): string {
  const total = Math.max(0, Math.floor(seconds));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${pad(m)}:${pad(s)}`;
}

/** Elapsed recording time, always h:mm:ss with two-digit hours. */
export function formatClock(seconds: number): string {
  const t = Math.max(0, Math.floor(seconds));
  return [Math.floor(t / 3600), Math.floor((t % 3600) / 60), t % 60].map(pad).join(":");
}

export function formatDuration(seconds: number): string {
  const minutes = Math.max(1, Math.round(seconds / 60));
  return minutes < 60 ? `${minutes} min` : `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}

export function formatDate(unixSeconds: number): string {
  return new Date(unixSeconds * 1000).toLocaleDateString("en-GB", { day: "numeric", month: "short" });
}

export function formatLongDate(unixSeconds: number): string {
  return new Date(unixSeconds * 1000).toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" });
}

export function formatTime(unixSeconds: number): string {
  const d = new Date(unixSeconds * 1000);
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export function formatDateTime(unixSeconds: number): string {
  return `${formatDate(unixSeconds)}, ${formatTime(unixSeconds)}`;
}

export function formatMegabytes(bytes: number): string {
  return Math.round(bytes / 1_000_000).toLocaleString("en-US");
}

export function meetingTitle(d: Date): string {
  const day = d.toLocaleDateString("en-GB", { day: "numeric", month: "short" });
  return `Meeting ${day} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}
