import type { Meta } from "../api";
import { formatDateTime, formatDuration } from "../format";
import { S } from "../strings";
import { Icon, type IconName } from "./Icon";

export function PaneHeader({ meta, extra = [] }: { meta: Meta; extra?: string[] }) {
  const details: { label: string; icon?: IconName; mono?: boolean }[] = [{ label: formatDateTime(meta.created_at), icon: "calendar", mono: true }];
  if (meta.duration_s > 0) details.push({ label: formatDuration(meta.duration_s), icon: "clock", mono: true });
  if (meta.original_name) details.push({ label: meta.original_name, icon: "import" });
  if (meta.source === "recorded") details.push(meta.online ? { label: S.online, icon: "online" } : { label: S.inPerson, icon: "mic" });
  details.push(...extra.map((label) => ({ label, icon: "people" } satisfies { label: string; icon: IconName })));
  return (
    <div className="pane-title">
      <h1>{meta.title}</h1>
      <p className="meta-row">
        {details.map(({ label, icon, mono }, i) => (
          <span className={mono ? "mono" : undefined} key={i}>{icon && <Icon name={icon} size={14} />}{label}</span>
        ))}
      </p>
    </div>
  );
}
