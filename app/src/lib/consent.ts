import type { ProcessingInfo } from "../api";
import { S } from "../strings.ts";

export function consentText(info: ProcessingInfo): string {
  switch (info.provider) {
    case "Local":
      return `${S.consentBody} ${S.consentOnDevice}`;
    case "OpenRouter":
      return `${S.consentBody} ${S.consentOpenRouter} ${S.consentCrossBorder}`;
    case "Self-hosted":
      return `${S.consentBody} ${S.consentSelfHosted(info.host)}`;
  }
}
