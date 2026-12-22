import assert from "node:assert/strict";
import test from "node:test";
import type { Settings } from "../api";
import {
  audioDeviceChoices,
  defaultAsrModelPlaceholder,
  defaultNotesModelPlaceholder,
  settingsForSave,
  visibleCredentialFields,
} from "./settings.ts";

const baseSettings: Settings = {
  retention: "days30",
  retention_notice_answered: true,
  asr_lang: "auto",
  mic_device: null,
  system_device: null,
  redact_pii_for_cloud: true,
  redaction_terms: [],
  local_live_draft: true,
  automatic_notes: false,
  asr_provider: "auto",
  asr_model: null,
  notes_provider: "auto",
  notes_model: null,
  custom_base_url: null,
  openai_api_key: null,
  openrouter_api_key: null,
  custom_api_key: null,
};

test("audio choices preserve capabilities and prefer the default for duplicate names", () => {
  const usb = { name: "USB", is_default: false, supports_input: false };
  const defaultUsb = { ...usb, is_default: true, supports_input: true };
  const builtIn = { name: "Built-in", is_default: false, supports_input: false };
  assert.deepEqual(audioDeviceChoices([usb, defaultUsb, builtIn], "USB"), {
    devices: [defaultUsb, builtIn], defaultDevice: defaultUsb, selectedDevice: defaultUsb,
  });
  assert.equal(audioDeviceChoices([builtIn], null).defaultDevice, undefined);
  assert.equal(audioDeviceChoices([builtIn], "disconnected").selectedDevice, undefined);
});

test("the settings payload cleans redaction terms and normalizes optional provider fields", () => {
  const draft: Settings = {
    ...baseSettings,
    asr_provider: "custom",
    asr_model: "  whisper-large-v3  ",
    notes_provider: "openrouter",
    notes_model: "   ",
    custom_base_url: " http://127.0.0.1:11434/v1 ",
    openai_api_key: "\t ",
    openrouter_api_key: " sk-or-test ",
    custom_api_key: "",
  };
  assert.deepEqual(settingsForSave({ draft, redactionTerms: " Pilot A \r\nClient\n\npilot a" }), {
    ...draft,
    asr_model: "whisper-large-v3",
    notes_model: null,
    custom_base_url: "http://127.0.0.1:11434/v1",
    openai_api_key: null,
    openrouter_api_key: "sk-or-test",
    custom_api_key: null,
    redaction_terms: ["Pilot A", "Client"],
  });
  const cleared = settingsForSave({ draft: { ...baseSettings, local_live_draft: false }, redactionTerms: "" });
  assert.equal(cleared.local_live_draft, false);
  assert.deepEqual(cleared.redaction_terms, []);
});

test("credential visibility follows selected providers and existing values", () => {
  assert.deepEqual(visibleCredentialFields(baseSettings), {
    showOpenAi: true,
    showOpenRouter: true,
    showCustom: false,
  });
  assert.deepEqual(visibleCredentialFields({ ...baseSettings, asr_provider: "local", notes_provider: "openai" }), {
    showOpenAi: true,
    showOpenRouter: false,
    showCustom: false,
  });
  assert.deepEqual(visibleCredentialFields({ ...baseSettings, asr_provider: "local", notes_provider: "custom" }), {
    showOpenAi: false,
    showOpenRouter: false,
    showCustom: true,
  });
  assert.deepEqual(
    visibleCredentialFields({
      ...baseSettings,
      asr_provider: "local",
      notes_provider: "openai",
      custom_base_url: "http://localhost:11434/v1",
      openrouter_api_key: "sk-or-saved",
    }),
    {
      showOpenAi: true,
      showOpenRouter: true,
      showCustom: true,
    },
  );
  assert.equal(defaultAsrModelPlaceholder("openai"), "Default: whisper-1");
  assert.equal(defaultAsrModelPlaceholder("openrouter"), "Default: openai/whisper-large-v3");
  assert.equal(defaultNotesModelPlaceholder("openai"), "Default: gpt-6-luna");
  assert.equal(defaultNotesModelPlaceholder("openrouter"), "Default: deepseek/deepseek-v3.2");
});
