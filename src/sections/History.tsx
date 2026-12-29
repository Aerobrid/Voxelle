import { useMemo, useState } from "react";
import { core } from "../ipc/bridge";
import { errorText, useCore } from "../state/useCore";
import { Gate } from "../components/Gate";
import { toast, useAppStore } from "../state/store";
import { groupByDay, matchesQuery } from "../state/derive";
import { IconCopy, IconTrash } from "../components/Icons";

function HistoryList({
  entries,
  query,
  onQuery,
  onAct,
}: {
  entries: import("../ipc/types").HistoryEntry[];
  query: string;
  onQuery: (v: string) => void;
  onAct: (p: Promise<unknown>, ok: string, refresh?: boolean) => void;
}) {
  const groups = useMemo(() => groupByDay(entries.filter((e) => matchesQuery(e, query))), [entries, query]);
  if (entries.length === 0) {
    return <div className="empty">No dictations yet.</div>;
  }
  return (
    <>
      <input
        className="input search"
        placeholder="Search history"
        value={query}
        onChange={(e) => onQuery(e.target.value)}
        aria-label="Search history"
      />
      {groups.length === 0 && <p className="faint">No matches for “{query}”.</p>}
      {groups.map((g) => (
        <div key={g.label}>
          <div className="day">{g.label}</div>
          {g.entries.map((e) => (
            <div className="entry" key={e.id}>
              <span className="entry__time">
                {new Date(e.createdAt).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" })}
              </span>
              <div>
                <p className="entry__text">{e.editedText ?? e.rawTranscript}</p>
                {e.editedText && <p className="entry__orig">Original: {e.rawTranscript}</p>}
              </div>
              <span className="entry__actions">
                <button
                  className="icon-btn"
                  title="Copy"
                  aria-label="Copy"
                  onClick={() => onAct(core.copyText(e.editedText ?? e.rawTranscript), "Copied to the clipboard.", false)}
                >
                  <IconCopy />
                </button>
                <button
                  className="icon-btn"
                  title="Delete"
                  aria-label="Delete"
                  onClick={() => onAct(core.deleteHistoryEntry(e.id), "Deleted.")}
                >
                  <IconTrash />
                </button>
              </span>
            </div>
          ))}
        </div>
      ))}
    </>
  );
}

export function History() {
  const lastResult = useAppStore((s) => s.lastResult);
  const [q, reload] = useCore(() => core.getHistory(), [lastResult]);
  const [query, setQuery] = useState("");
  const [confirmClear, setConfirmClear] = useState(false);

  const act = (p: Promise<unknown>, ok: string, refresh = true) =>
    p.then(
      () => {
        toast(ok);
        if (refresh) reload();
      },
      (e) => toast(errorText(e), "error"),
    );

  return (
    <div className="page">
      <div className="page__head page__head--split">
        <div>
          <h1>History</h1>
          <p className="sub">Stored locally on this device.</p>
        </div>
        {q.status === "ok" && q.data.length > 0 && (
          <div className="actions">
            <button
              className="btn btn--ghost btn--sm"
              onClick={() => core.exportHistory().then((p) => toast(`Exported to ${p}`), (e) => toast(errorText(e), "error"))}
            >
              Export
            </button>
            {confirmClear ? (
              <>
                <button
                  className="btn btn--danger btn--sm"
                  onClick={() => {
                    setConfirmClear(false);
                    act(core.clearHistory(), "History cleared.");
                  }}
                >
                  Delete all {q.data.length}
                </button>
                <button className="btn btn--ghost btn--sm" onClick={() => setConfirmClear(false)}>
                  Keep
                </button>
              </>
            ) : (
              <button className="btn btn--ghost btn--sm" onClick={() => setConfirmClear(true)}>
                Clear…
              </button>
            )}
          </div>
        )}
      </div>

      <Gate q={q}>
        {(entries) => <HistoryList entries={entries} query={query} onQuery={setQuery} onAct={act} />}
      </Gate>
    </div>
  );
}
