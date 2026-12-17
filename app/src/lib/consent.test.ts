import assert from "node:assert/strict";
import { test } from "node:test";
import { consentText } from "./consent.ts";

test("local processing consent explains that transcription stays on this computer", () => {
  const text = consentText({ provider: "Local" });
  assert.match(text, /agree before you start recording/);
  assert.match(text, /recorded and transcribed on this computer/);
  assert.doesNotMatch(text, /sent to/);
});

test("cloud processing consent discloses cloud transcription and UU PDP without exposing vendor names", () => {
  for (const provider of ["OpenAI", "OpenRouter"] as const) {
    const text = consentText({ provider });
    assert.match(text, /Audio clips are sent to a cloud service/);
    assert.match(text, /If you generate notes, the app sends the transcript, scratchpad, live markers and bookmarks to the cloud service/);
    assert.match(text, /cross-border transfer.*UU PDP/);
    assert.doesNotMatch(text, /OpenAI|OpenRouter/);
  }
});

test("self-hosted consent identifies the configured host and what goes there", () => {
  const text = consentText({ provider: "Self-hosted", host: "models.internal:8080" });
  assert.match(text, /Audio clips are sent to the self-hosted server at models\.internal:8080/);
  assert.match(text, /If you generate notes, the app sends the transcript, scratchpad, live markers and bookmarks to that server/);
  assert.doesNotMatch(text, /OpenAI|OpenRouter/);
});
