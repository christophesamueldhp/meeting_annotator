import type { AsrProvider, AudioDeviceInfo, NotesProviderChoice, Settings } from "../api";

export const ASR_PROVIDERS: readonly AsrProvider[] = ["auto", "local", "openai", "openrouter", "custom"];
export const NOTES_PROVIDERS: readonly NotesProviderChoice[] = ["auto", "openai", "openrouter", "custom"];

export const ASR_MODEL_PRESETS: readonly string[] = [
  "whisper-1",
  "gpt-4o-transcribe",
  "gpt-4o-mini-transcribe",
  "openai/whisper-large-v3",
  "openai/whisper-large-v3-turbo",
  "mistralai/voxtral-small-24b-2507",
];

export const NOTES_MODEL_PRESETS: readonly string[] = [
  "gpt-4o-mini",
  "gpt-4.1-mini",
  "gpt-6-luna",
  "deepseek/deepseek-v3.2",
  "anthropic/claude-sonnet-4",
  "google/gemini-2.5-flash",
];

export function cleanRedactionTerms(terms: string[]): string[] {
  const seen = new Set<string>();
  return terms.flatMap((term) => term.split(/\r?\n/)).map((term) => term.trim()).filter((term) => {
    const key = term.toLowerCase();
    if (!term || seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

export function normalizeOptionalText(value: string | null | undefined): string | null {
  const trimmed = value?.trim() ?? "";
  return trimmed ? trimmed : null;
}

export function normalizeProviderSettings(settings: Settings): Settings {
  return {
    ...settings,
    asr_model: normalizeOptionalText(settings.asr_model),
    notes_model: normalizeOptionalText(settings.notes_model),
    custom_base_url: normalizeOptionalText(settings.custom_base_url),
    openai_api_key: normalizeOptionalText(settings.openai_api_key),
    openrouter_api_key: normalizeOptionalText(settings.openrouter_api_key),
    custom_api_key: normalizeOptionalText(settings.custom_api_key),
  };
}

export function settingsForSave({ draft, redactionTerms }: {
  draft: Settings;
  redactionTerms: string;
}): Settings {
  return {
    ...normalizeProviderSettings(draft),
    redaction_terms: cleanRedactionTerms([redactionTerms]),
  };
}

export function defaultAsrModelPlaceholder(provider: AsrProvider): string {
  switch (provider) {
    case "openai":
      return "Default: whisper-1";
    case "openrouter":
      return "Default: openai/whisper-large-v3";
    case "custom":
      return "Model ID on your server";
    case "auto":
      return "Default for active provider";
    case "local":
      return "";
  }
}

export function defaultNotesModelPlaceholder(provider: NotesProviderChoice): string {
  switch (provider) {
    case "openai":
      return "Default: gpt-6-luna";
    case "openrouter":
      return "Default: deepseek/deepseek-v3.2";
    case "custom":
      return "Model ID on your server";
    case "auto":
      return "Default for active provider";
  }
}

export function visibleCredentialFields(draft: Settings) {
  const showCustom =
    draft.asr_provider === "custom" ||
    draft.notes_provider === "custom" ||
    normalizeOptionalText(draft.custom_base_url) !== null ||
    normalizeOptionalText(draft.custom_api_key) !== null;
  const showOpenAi =
    draft.asr_provider === "openai" ||
    draft.asr_provider === "auto" ||
    draft.notes_provider === "openai" ||
    draft.notes_provider === "auto" ||
    normalizeOptionalText(draft.openai_api_key) !== null;
  const showOpenRouter =
    draft.asr_provider === "openrouter" ||
    draft.asr_provider === "auto" ||
    draft.notes_provider === "openrouter" ||
    draft.notes_provider === "auto" ||
    normalizeOptionalText(draft.openrouter_api_key) !== null;
  return { showOpenAi, showOpenRouter, showCustom };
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
