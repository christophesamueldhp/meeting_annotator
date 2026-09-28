import { S } from "../strings";

const COUNTS = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];

interface Props {
  value: number | null;
  onChange: (n: number | null) => void;
  /** Online meetings count only the remote participants, so one is a valid answer. */
  online?: boolean;
}

/** `null` means automatic speaker count. */
export function SpeakersSelect({ value, onChange, online = false }: Props) {
  const counts = online ? COUNTS : COUNTS.slice(1);
  return (
    <label className="speakers-select">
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
