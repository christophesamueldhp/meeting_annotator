import assert from "node:assert/strict";
import { test } from "node:test";
import { consentText } from "./consent.ts";

test("local processing consent explains that transcription stays on this computer", () => {
  const text = consentText({ provider: "Local", api_key_stored: false, api_key_source: "none" });
  assert.match(text, /agree before you start recording/);
  assert.match(text, /recorded and transcribed on this computer/);
  assert.doesNotMatch(text, /sent to/);
});

test("cloud processing consent names the provider and both types of data sent", () => {
  const text = consentText({ provider: "OpenRouter", api_key_stored: true, api_key_source: "keychain" });
  assert.match(text, /Audio clips are sent to OpenRouter/);
  assert.match(text, /If you generate notes, the transcript is sent to OpenRouter/);
  assert.match(text, /cross-border transfer.*UU PDP/);
});

test("self-hosted consent identifies the configured host and what goes there", () => {
  const text = consentText({ provider: "Self-hosted", host: "models.internal:8080", api_key_stored: false, api_key_source: "env" });
  assert.match(text, /Audio clips are sent to the self-hosted server at models\.internal:8080/);
  assert.match(text, /If you generate notes, the transcript is sent to that server/);
  assert.doesNotMatch(text, /OpenRouter/);
});
