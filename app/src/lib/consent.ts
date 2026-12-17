import type { ProcessingInfo } from "../api";
import { S } from "../strings.ts";

export function consentText(info: ProcessingInfo, destination: string | null = null): string {
  if (destination) {
    const audio = info.provider === "Local" ? S.consentOnDevice
      : info.provider === "Self-hosted" ? S.consentSelfHosted(info.host) : S.consentCloud;
    return [S.consentBody, audio,
      `After transcription, Unified Notes automatically sends the transcript, scratchpad, live markers and bookmarks to ${destination}. Confirm everyone agrees to this transfer or turn off automatic notes in Settings.`,
      S.consentCrossBorder].join(" ");
  }
  switch (info.provider) {
    case "Local":
      return [S.consentBody, S.consentOnDevice].join(" ");
    case "OpenAI":
    case "OpenRouter":
      return [S.consentBody, S.consentCloud, S.consentNotes("the cloud service"), S.consentCrossBorder].join(" ");
    case "Self-hosted":
      return [S.consentBody, S.consentSelfHosted(info.host), S.consentNotes("that server")].join(" ");
  }
}
