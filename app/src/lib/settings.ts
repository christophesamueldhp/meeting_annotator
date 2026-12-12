import type { AudioDeviceInfo, ProcessingInfo, Settings } from "../api";

export function settingsForSave({ draft, glossary }: { draft: Settings; glossary: string }): Settings {
  return {
    ...draft,
    api_base_url: draft.api_base_url?.trim() || null,
    glossary: glossary.split("\n"),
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
