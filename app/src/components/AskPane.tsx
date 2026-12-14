import { useRef, useState } from "react";
import { api, errorText, type Meta, type QaAnswer, type QaCitation } from "../api";
import { formatTimestamp } from "../format";
import { S } from "../strings";
import { Icon } from "./Icon";

interface Props {
  currentMeeting: Pick<Meta, "id" | "title"> | undefined;
  onCitation: (citation: QaCitation) => void;
}

interface Turn {
  id: number;
  question: string;
  response: QaAnswer;
}

type RequestState =
  | { kind: "idle" }
  | { kind: "asking" | "cancelling"; question: string };

interface PendingAsk {
  cancellation: Promise<void> | null;
}

export function AskPane({ currentMeeting, onCitation }: Props) {
  const [scope, setScope] = useState<"all" | "current">("all");
  const [draft, setDraft] = useState("");
  const [turns, setTurns] = useState<Turn[]>([]);
  const [request, setRequest] = useState<RequestState>({ kind: "idle" });
  const [error, setError] = useState("");
  const active = useRef<PendingAsk | null>(null);
  const turnId = useRef(0);
  const busy = request.kind !== "idle";
  const meetingId = scope === "current" ? currentMeeting?.id ?? null : null;

  async function ask(input: string) {
    const question = input.trim();
    if (active.current || !question) return;
    const pending: PendingAsk = { cancellation: null };
    active.current = pending;
    setRequest({ kind: "asking", question });
    setError("");
    setDraft("");
    try {
      const response = await api.askMeetings(question, meetingId);
      if (!pending.cancellation) {
        const id = ++turnId.current;
        setTurns((previous) => [{ id, question, response }, ...previous]);
      }
    } catch (failure) {
      if (!pending.cancellation) {
        setError(errorText(failure));
        setDraft(question);
      }
    } finally {
      await pending.cancellation;
      active.current = null;
      setRequest({ kind: "idle" });
    }
  }

  function cancel() {
    if (!active.current || active.current.cancellation || request.kind !== "asking") return;
    setRequest({ kind: "cancelling", question: request.question });
    active.current.cancellation = api.cancelAsk().catch((failure: unknown) => {
      setError(errorText(failure));
    });
  }

  return (
    <section className="pane-body ask-pane" aria-labelledby="ask-title">
      <header className="ask-header">
        <h1 id="ask-title">{S.askMeetings}</h1>
        <div className="ask-tools">
          <select
            aria-label={S.askScope}
            value={meetingId === null ? "all" : "current"}
            disabled={busy}
            onChange={(event) => setScope(event.currentTarget.value === "current" ? "current" : "all")}
          >
            <option value="all">{S.askAll}</option>
            <option value="current" disabled={!currentMeeting}>
              {currentMeeting ? `${S.askCurrent} · ${currentMeeting.title}` : S.askCurrent}
            </option>
          </select>
          {turns.length > 0 && (
            <button className="btn btn-secondary" type="button" disabled={busy} onClick={() => {
              setTurns([]);
              setError("");
              setDraft("");
            }}>{S.askClear}</button>
          )}
        </div>
      </header>
      <form className="ask-composer" onSubmit={(event) => {
        event.preventDefault();
        void ask(draft);
      }}>
        <textarea
          aria-label={S.askQuestion}
          placeholder={S.askPlaceholder}
          rows={2}
          value={draft}
          disabled={busy}
          onChange={(event) => setDraft(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
              event.preventDefault();
              event.currentTarget.form?.requestSubmit();
            }
          }}
        />
        {busy ? (
          <button className="btn btn-secondary" type="button" disabled={request.kind === "cancelling"} onClick={cancel}>
            {request.kind === "cancelling" ? S.cancelling : S.cancel}
          </button>
        ) : (
          <button className="btn btn-primary" type="submit" disabled={!draft.trim()}>
            {S.askSubmit}<Icon name="arrow" size={14} />
          </button>
        )}
      </form>
      {error && <p className="ask-error" role="alert">{error}</p>}
      {request.kind !== "idle" && (
        <div className="ask-turn" role="status">
          <h2>{request.question}</h2>
          <p className="ask-meta">{request.kind === "cancelling" ? S.cancelling : S.askWaiting}</p>
        </div>
      )}
      {!busy && turns.length === 0 && (
        <div className="ask-starters">
          {S.askStarters.map((question) => (
            <button className="btn btn-secondary" key={question} type="button" onClick={() => void ask(question)}>
              {question}<Icon name="arrow" size={14} />
            </button>
          ))}
        </div>
      )}
      <div className="ask-history" aria-live="polite">
        {turns.map(({ id, question, response }) => (
          <article className="ask-turn" key={id}>
            <h2>{question}</h2>
            <p className="ask-answer">{response.answer}</p>
            <div className="ask-meta">
              <span>{response.model}</span>
              <span>{S.askSearched(response.searched_meetings)}</span>
              {response.redacted_items > 0 && (
                <span className="ask-shield" title={S.askShielded(response.redacted_items)}>
                  {S.notesPrivacy} · {response.redacted_items}
                </span>
              )}
            </div>
            {response.citations.length > 0 && (
              <div className="ask-evidence">
                <h3>{S.askEvidence}</h3>
                <ul>
                  {response.citations.map((citation, index) => (
                    <li key={index}>
                      <button type="button" className="ask-citation" onClick={() => onCitation(citation)}>
                        <span className="ask-citation-meta">
                          <strong>{citation.meeting_title}</strong>
                          {citation.speaker && <span>{citation.speaker}</span>}
                          {citation.timestamp_s !== null && <span className="mono">[{formatTimestamp(citation.timestamp_s)}]</span>}
                          <Icon name="arrow" size={14} />
                        </span>
                        <span className="ask-quote">{citation.quote}</span>
                      </button>
                    </li>
                  ))}
                </ul>
              </div>
            )}
          </article>
        ))}
      </div>
    </section>
  );
}
