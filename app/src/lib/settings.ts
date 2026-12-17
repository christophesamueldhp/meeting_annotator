import type { AudioDeviceInfo, Settings } from "../api";

export function cleanRedactionTerms(terms: string[]): string[] {
  const seen = new Set<string>();
  return terms.flatMap((term) => term.split(/\r?\n/)).map((term) => term.trim()).filter((term) => {
    const key = term.toLowerCase();
    if (!term || seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

export function settingsForSave({ draft, redactionTerms }: {
  draft: Settings;
  redactionTerms: string;
}): Settings {
  return {
    ...draft,
    redaction_terms: cleanRedactionTerms([redactionTerms]),
  };
}

export function audioDeviceChoices(devices: AudioDeviceInfo[], selected: string | null) {
  const byName = new Map<string, AudioDeviceInfo>();
  for (const device of devices) {
    if (!byName.has(device.name) || device.is_default) byName.set(device.name, device);
  }
  return {
    devices: [...byName.values()],
    defaultDevice: devices.find((device) => device.is_default),
    selectedDevice: selected === null ? undefined : byName.get(selected),
  };
}
