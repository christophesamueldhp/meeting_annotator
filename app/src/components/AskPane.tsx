import { useEffect, useRef, useState, type Dispatch, type SetStateAction } from "react";
import { api, errorText, type Meta, type QaAnswer, type QaCitation } from "../api";
import { formatTimestamp } from "../format";
import { S } from "../strings";
import { Icon } from "./Icon";

export interface AskTurn {
  id: number;
  meetingId: string | null;
  sourceTitle: string;
  inserted: boolean;
  question: string;
  response: QaAnswer;
}

interface Props {
  docked: boolean;
  expanded: boolean;
  onExpand: (open: boolean) => void;
  currentMeeting: Pick<Meta, "id" | "title"> | undefined;
  turns: readonly AskTurn[];
  onTurnsChange: Dispatch<SetStateAction<AskTurn[]>>;
  onInsert: (id: string, answer: string) => boolean;
  onCitation: (citation: QaCitation) => void;
}

type RequestState =
  | { kind: "idle" }
  | { kind: "asking"; question: string; answerDraft: string; source: string | null; sourceTitle: string }
  | { kind: "cancelling"; question: string };

interface PendingAsk {
  cancellation: Promise<void> | null;
}

let nextTurnId = 0;

export function AskPane({ docked, expanded, onExpand, currentMeeting, turns, onTurnsChange, onInsert, onCitation }: Props) {
  const [scope, setScope] = useState<"all" | "current">("all");
  const [draft, setDraft] = useState("");
  const [request, setRequest] = useState<RequestState>({ kind: "idle" });
  const [error, setError] = useState("");
  const active = useRef<PendingAsk | null>(null);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);
  const busy = request.kind !== "idle";
  const meetingId = scope === "current" ? currentMeeting?.id ?? null : null;

  useEffect(() => {
    setScope(docked && currentMeeting ? "current" : "all");
  }, [docked, currentMeeting?.id]);

  const composer = useRef<HTMLTextAreaElement>(null);
  const opener = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (docked && expanded) composer.current?.focus();
  }, [docked, expanded]);
  function collapse() {
    onExpand(false);
    requestAnimationFrame(() => opener.current?.focus());
  }

  async function ask(input: string) {
    const question = input.trim();
    if (active.current || !question) return;
    const pending: PendingAsk = { cancellation: null };
    active.current = pending;
    const sourceTitle = meetingId && currentMeeting ? currentMeeting.title : S.askAll;
    setRequest({ kind: "asking", question, answerDraft: "", source: meetingId, sourceTitle });
    setError("");
    setDraft("");
    try {
      const response = await api.askMeetings(question, meetingId, (answerDraft: string) => {
        if (!mounted.current || active.current !== pending || pending.cancellation) return;
        setRequest({ kind: "asking", question, answerDraft, source: meetingId, sourceTitle });
      });
      if (!pending.cancellation) {
        const id = ++nextTurnId;
        onTurnsChange((previous) => [{ id, meetingId, question, response, inserted: false,
          sourceTitle }, ...previous]);
      }
    } catch (failure) {
      if (!pending.cancellation && mounted.current) {
        setError(errorText(failure));
        setDraft(question);
      }
    } finally {
      if (pending.cancellation) {
        await pending.cancellation;
        if (mounted.current) setDraft(input);
      }
      active.current = null;
      if (mounted.current) setRequest({ kind: "idle" });
    }
  }

  function cancel() {
    if (!active.current || active.current.cancellation || request.kind !== "asking") return;
    setRequest({ kind: "cancelling", question: request.question });
    active.current.cancellation = api.cancelAsk().catch((failure: unknown) => {
      setError(errorText(failure));
    });
  }

  if (docked && !expanded) return <button className="ask-opener" ref={opener} aria-expanded={false} onClick={() => onExpand(true)}>
    <Icon name="help" /><span>{busy ? S.askWaiting : draft || (meetingId ? "Ask this meeting…" : "Ask across meetings…")}</span>
    <Icon name="arrow" />
  </button>;

  return (
    <section onKeyDown={event => {
      if (docked && event.key === "Escape" && !event.nativeEvent.isComposing && !event.defaultPrevented) {
        event.preventDefault();
        collapse();
      }
    }} className="pane-body ask-pane" data-expanded={expanded || undefined} aria-labelledby="ask-title">
      <header className="ask-header">
        <h1 id="ask-title">{S.askMeetings}</h1>
        <div className="ask-tools">
          {docked && <button className="icon-btn" aria-label="Collapse Ask" onClick={collapse}><Icon name="close" /></button>}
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
              onTurnsChange([]);
              setError("");
              setDraft("");
            }}>{S.askClear}</button>
          )}
        </div>
      </header>
      <form className="ask-composer" onSubmit={(event) => {
        event.preventDefault();
        onExpand(true);
        void ask(draft);
      }}>
        <textarea
          aria-label={S.askQuestion}
          placeholder={docked ? meetingId ? "Ask this meeting…" : "Ask across meetings…" : S.askPlaceholder}
          ref={composer}
          rows={docked ? 1 : 2}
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
          <button className="btn btn-secondary" type="button" disabled={request.kind === "cancelling"} onClick={(event) => {
            event.preventDefault();
            cancel();
          }}>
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
        <div className="ask-turn">
          <h2>{request.question}</h2>
          <p className="ask-meta" role="status">
            {request.kind === "cancelling" ? S.cancelling : request.source !== meetingId
              ? `${S.askWaiting} · ${request.sourceTitle}`
              : request.answerDraft ? "Draft · Answer in progress…" : S.askWaiting}
          </p>
          {request.kind === "asking" && request.source === meetingId && request.answerDraft && (
            <p className="ask-answer">{request.answerDraft}</p>
          )}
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
        {turns.map(({ id, question, response, meetingId: source, sourceTitle, inserted }) => (
          <article className="ask-turn" key={id}>
            <h2>{question}</h2>
            <p className="ask-answer">{response.answer}</p>
            <AnswerTools answer={response.answer} inserted={inserted} insert={docked && source && source === currentMeeting?.id
              ? () => {
                if (onInsert(source, response.answer)) {
                  onTurnsChange(previous => previous.map(turn => turn.id === id ? { ...turn, inserted: true } : turn));
                }
              } : undefined} />
            <div className="ask-meta">
              <span>{sourceTitle}</span>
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

function AnswerTools({ answer, inserted, insert }: { answer: string; inserted: boolean; insert?: () => void }) {
  const [copy, setCopy] = useState<"idle" | "copied" | "failed">("idle");
  useEffect(() => {
    if (copy === "idle") return;
    const timer = setTimeout(() => setCopy("idle"), 2200);
    return () => clearTimeout(timer);
  }, [copy]);
  return <div className="ask-answer-tools" aria-live="polite">
    <button className="btn btn-quiet compact" onClick={async () => {
      try {
        await navigator.clipboard.writeText(answer);
        setCopy("copied");
      } catch {
        setCopy("failed");
      }
    }}><Icon name={copy === "copied" ? "check" : "copy"} />{copy === "copied" ? "Copied" : copy === "failed" ? "Copy failed" : "Copy"}</button>
    {insert && <button className="btn btn-quiet compact" disabled={inserted}
      onClick={insert}>{inserted ? "Inserted" : "Insert into notes"}</button>}
  </div>;
}
