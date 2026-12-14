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
  assert.match(text, /If you generate notes, the app sends the transcript, scratchpad, live markers and bookmarks to OpenRouter/);
  assert.match(text, /cross-border transfer.*UU PDP/);
});

test("self-hosted consent identifies the configured host and what goes there", () => {
  const text = consentText({ provider: "Self-hosted", host: "models.internal:8080", api_key_stored: false, api_key_source: "env" });
  assert.match(text, /Audio clips are sent to the self-hosted server at models\.internal:8080/);
  assert.match(text, /If you generate notes, the app sends the transcript, scratchpad, live markers and bookmarks to that server/);
  assert.doesNotMatch(text, /OpenRouter/);
});

test("local transcription with independent OpenRouter notes names the data sent across borders", () => {
  const text = consentText({ provider: "Local", api_key_stored: false, api_key_source: "none" }, "https://openrouter.ai/api/v1");
  assert.match(text, /recorded and transcribed on this computer/);
  assert.match(text, /bookmarks to OpenRouter/);
  assert.match(text, /cross-border transfer.*UU PDP/);
});

test("OpenRouter transcription with loopback notes keeps the audio disclosure", () => {
  const text = consentText({ provider: "OpenRouter", api_key_stored: true, api_key_source: "keychain" }, "http://[::1]:1234/v1");
  assert.match(text, /Audio clips are sent to OpenRouter/);
  assert.match(text, /notes server runs on this computer/);
  assert.match(text, /cross-border transfer.*UU PDP/);
});
