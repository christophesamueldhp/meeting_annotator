import assert from "node:assert/strict";
import test from "node:test";
import type { Settings } from "../api";
import { audioDeviceChoices, settingsForSave } from "./settings.ts";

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

test("the settings payload cleans redaction terms and preserves local live draft", () => {
  const draft = {
    retention: "days30",
    retention_notice_answered: true,
    asr_lang: "auto",
    mic_device: null,
    system_device: null,
    redact_pii_for_cloud: true,
    redaction_terms: [],
    local_live_draft: true,
    automatic_notes: false,
  } satisfies Settings;
  assert.deepEqual(settingsForSave({ draft, redactionTerms: " Pilot A \r\nClient\n\npilot a" }), {
    ...draft,
    redaction_terms: ["Pilot A", "Client"],
  });
  const cleared = settingsForSave({ draft: { ...draft, local_live_draft: false }, redactionTerms: "" });
  assert.equal(cleared.local_live_draft, false);
  assert.deepEqual(cleared.redaction_terms, []);
});
