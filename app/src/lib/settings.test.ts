import assert from "node:assert/strict";
import test from "node:test";
import type { Settings } from "../api";
import { apiKeyControls, audioDeviceChoices, settingsForSave } from "./settings.ts";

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

test("credential controls only clear a key stored for the saved endpoint", () => {
  const savedUrl = "http://models.internal/v1";
  const input = { savedUrl, draftUrl: `  ${savedUrl}  ` };
  assert.deepEqual(apiKeyControls({
    ...input,
    info: { provider: "Self-hosted", host: "models.internal", api_key_stored: true, api_key_source: "keychain" },
  }), { needsSave: false, canEdit: true, canClear: true });
  assert.deepEqual(apiKeyControls({
    ...input,
    info: { provider: "Self-hosted", host: "models.internal", api_key_stored: false, api_key_source: "env" },
  }), { needsSave: false, canEdit: true, canClear: false });
  assert.deepEqual(apiKeyControls({ ...input, info: null }), { needsSave: false, canEdit: false, canClear: false });
});

test("an unsaved endpoint cannot change the previous endpoint's key", () => {
  assert.deepEqual(apiKeyControls({
    savedUrl: null,
    draftUrl: "http://models.internal/v1",
    info: { provider: "OpenRouter", api_key_stored: true, api_key_source: "keychain" },
  }), { needsSave: true, canEdit: false, canClear: false });
});

test("the settings payload preserves the local live draft toggle and clears a blank API base URL", () => {
  const draft = {
    retention: "days30",
    retention_notice_answered: true,
    asr_lang: "auto",
    glossary: [],
    mic_device: null,
    system_device: null,
    api_base_url: " http://models.internal:8000/v1 ",
    local_live_draft: true,
  } satisfies Settings;
  assert.deepEqual(settingsForSave({ draft, glossary: "Ceiba\nHelix" }), {
    ...draft, glossary: ["Ceiba", "Helix"], api_base_url: "http://models.internal:8000/v1",
  });
  const cleared = settingsForSave({ draft: { ...draft, api_base_url: " ", local_live_draft: false }, glossary: "Ceiba" });
  assert.equal(cleared.api_base_url, null);
  assert.equal(cleared.local_live_draft, false);
});
