import type { AudioDeviceInfo, ProcessingInfo, Settings } from "../api";

export const NOTES_SERVERS = {
  ollama: "http://localhost:11434/v1",
  lmStudio: "http://localhost:1234/v1",
};

export function cleanNotesPreferences(settings: Pick<Settings, "notes_api_base_url" | "notes_model">) {
  return {
    notes_api_base_url: settings.notes_api_base_url?.trim() || null,
    notes_model: settings.notes_model?.trim() || null,
  };
}

export function cleanRedactionTerms(terms: string[]): string[] {
  const seen = new Set<string>();
  return terms.flatMap((term) => term.split(/\r?\n/)).map((term) => term.trim()).filter((term) => {
    const key = term.toLowerCase();
    if (!term || seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

export function settingsForSave({ draft, glossary, redactionTerms }: {
  draft: Settings;
  glossary: string;
  redactionTerms: string;
}): Settings {
  return {
    ...draft,
    api_base_url: draft.api_base_url?.trim() || null,
    ...cleanNotesPreferences(draft),
    glossary: glossary.split("\n"),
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

export function apiKeyControls({ info, savedUrl, draftUrl }: {
  info: ProcessingInfo | null;
  savedUrl: Settings["api_base_url"];
  draftUrl: Settings["api_base_url"];
}) {
  const needsSave = (savedUrl?.trim() ?? "") !== (draftUrl?.trim() ?? "");
  const canEdit = info !== null && !needsSave;
  return { needsSave, canEdit, canClear: canEdit && info.api_key_stored };
}
