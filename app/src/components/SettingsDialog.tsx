import { useState } from "react";
import type { Retention } from "../api";
import { S } from "../strings";
import { Confirm } from "./Confirm";

export const RETENTIONS: Retention[] = ["days7", "days30", "days90", "never"];

interface Props {
  retention: Retention;
  onSave: (retention: Retention) => void;
  onCancel: () => void;
}

export function SettingsDialog({ retention, onSave, onCancel }: Props) {
  const [value, setValue] = useState(retention);
  return (
    <Confirm title={S.settings} body={S.retentionBody} confirmLabel={S.save} onConfirm={() => onSave(value)} onCancel={onCancel}>
      <label className="stacked-label">
        {S.retentionLabel}
        <select value={value} onChange={(e) => setValue(e.target.value as Retention)}>
          {RETENTIONS.map((r) => (
            <option key={r} value={r}>
              {S.retentions[r]}
            </option>
          ))}
        </select>
      </label>
    </Confirm>
  );
}
