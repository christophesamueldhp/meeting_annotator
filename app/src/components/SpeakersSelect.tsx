import { S } from "../strings";

const COUNTS = [2, 3, 4, 5, 6, 7, 8, 9, 10];

/** `null` means automatic speaker count. */
export function SpeakersSelect({ value, onChange }: { value: number | null; onChange: (n: number | null) => void }) {
  return (
    <label className="speakers-select">
      {S.speakers}
      <select value={value ?? ""} onChange={(e) => onChange(e.target.value ? Number(e.target.value) : null)}>
        <option value="">{S.auto}</option>
        {COUNTS.map((n) => (
          <option key={n} value={n}>
            {n}
          </option>
        ))}
      </select>
    </label>
  );
}
