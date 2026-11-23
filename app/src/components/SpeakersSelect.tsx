import { S } from "../strings";

const COUNTS = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];

interface Props {
  value: number | null;
  onChange: (n: number | null) => void;
  online?: boolean;
  stacked?: boolean;
}

export function SpeakersSelect({ value, onChange, online = false, stacked = false }: Props) {
  const counts = online ? COUNTS : COUNTS.slice(1);
  return (
    <label className={stacked ? "stacked-label" : "speakers-select"}>
      {online ? S.otherParticipants : S.speakers}
      <select value={value ?? ""} onChange={(e) => onChange(e.target.value ? Number(e.target.value) : null)}>
        <option value="">{S.auto}</option>
        {counts.map((n) => (
          <option key={n} value={n}>
            {n}
          </option>
        ))}
      </select>
    </label>
  );
}
