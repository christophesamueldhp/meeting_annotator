import type { Meta, NotesLang, Settings } from "../api";

interface AutomaticRequest {
  id: string;
  consent: string;
  lang: NotesLang;
}

export function automaticNotes() {
  const pending = new Map<string, string>();
  return {
    record(id: string, destination: string | null) {
      if (destination) pending.set(id, destination);
    },
    forget(id: string) {
      pending.delete(id);
    },
    take({ id, status }: Pick<Meta, "id" | "status">, settings: Pick<Settings, "automatic_notes" | "asr_lang"> | null): AutomaticRequest | null {
      const consent = pending.get(id);
      if (!consent || status === "recording" || status === "queued" || status === "transcribing") return null;
      pending.delete(id);
      if (status !== "ready" || !settings?.automatic_notes) return null;
      return { id, consent, lang: settings.asr_lang === "en" ? "en" : "id" };
    },
  };
}

export async function generateAfterFlush(
  request: AutomaticRequest,
  saves: { settled(id: string): Promise<void> },
  annotations: { flush(id: string): Promise<void> },
  generate: (...args: Parameters<typeof import("../api").api.generateNotes>) => Promise<unknown>,
) {
  await saves.settled(request.id);
  await annotations.flush(request.id);
  await generate(request.id, request.lang, "general", null, "automatic", request.consent);
}
