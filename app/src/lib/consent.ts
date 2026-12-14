import type { ProcessingInfo } from "../api";
import { S } from "../strings.ts";

export function consentText(info: ProcessingInfo, notesApiBaseUrl?: string | null): string {
  const notesUrl = notesApiBaseUrl && URL.canParse(notesApiBaseUrl) ? new URL(notesApiBaseUrl) : null;
  const speech = {
    Local: S.consentOnDevice,
    OpenRouter: S.consentOpenRouter,
    "Self-hosted": info.provider === "Self-hosted" ? S.consentSelfHosted(info.host) : "",
  }[info.provider];
  const notesUseOpenRouter = notesUrl ? notesUrl.host === "openrouter.ai" : info.provider === "OpenRouter";
  const disclosure = info.provider === "OpenRouter" || notesUseOpenRouter ? S.consentCrossBorder : "";
  const messages = [S.consentBody, speech];
  if (notesUseOpenRouter) messages.push(S.consentNotes("OpenRouter"));
  else if (notesUrl && ["localhost", "127.0.0.1", "[::1]"].includes(notesUrl.hostname)) messages.push(S.consentNotesLocal);
  else if (notesUrl) messages.push(S.consentNotes(`the server at ${notesUrl.host}`));
  else if (info.provider === "Self-hosted") messages.push(S.consentNotes("that server"));
  if (disclosure) messages.push(disclosure);
  return messages.join(" ");
}
