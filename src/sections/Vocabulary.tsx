import { useState } from "react";
import { core } from "../ipc/bridge";
import type { Settings, VocabWord } from "../ipc/types";
import { errorText, useCore } from "../state/useCore";
import { toast } from "../state/store";
import { Gate } from "../components/Gate";
import { Select } from "../components/Select";
import { Switch } from "../components/Switch";

const REGISTERS: Array<[Settings["vocabRegister"], string]> = [
  ["everyday", "Everyday precision"],
  ["academic", "Academic"],
  ["technical", "Technical"],
  ["literary", "Literary"],
  ["historical", "Historical"],
  ["advanced", "Advanced"],
];

function WordCard({
  w,
  onStatus,
}: {
  w: VocabWord;
  onStatus: (word: string, status: VocabWord["status"]) => void;
}) {
  return (
    <div className="card">
      <div className="row-between" style={{ alignItems: "flex-start" }}>
        <div>
          <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
            <h2 style={{ margin: 0, fontSize: "16px", fontWeight: 600 }}>{w.word}</h2>
            {w.pos && <span className="tag">{w.pos}</span>}
            {w.register && <span className="tag tag--accent">{w.register}</span>}
            {w.practiceCount > 0 && <span className="tag tag--ok">Practiced {w.practiceCount}×</span>}
          </div>
          {w.definition && <p style={{ margin: "6px 0 4px" }}>{w.definition}</p>}
          {w.example && <p className="muted small" style={{ margin: "2px 0" }}>Example: “{w.example}”</p>}
          {w.originalPhrase && (
            <p className="faint small" style={{ margin: "4px 0 0" }}>
              From your speech: “{w.originalPhrase}”
            </p>
          )}
          {w.reason && <p className="small muted" style={{ margin: "4px 0 0" }}>{w.reason}</p>}
          {w.differences && <p className="small faint" style={{ margin: "4px 0 0" }}>{w.differences}</p>}
        </div>
      </div>
      <div className="actions" style={{ marginTop: 12 }}>
        {w.status !== "saved" && (
          <button className="btn btn--primary btn--sm" onClick={() => onStatus(w.word, "saved")}>
            Save
          </button>
        )}
        {(w.status === "saved" || w.status === "practiced") && (
          <button className="btn btn--sm" onClick={() => onStatus(w.word, "practiced")}>
            Practice (+1)
          </button>
        )}
        {w.status !== "known" && (
          <button className="btn btn--ghost btn--sm" onClick={() => onStatus(w.word, "known")}>
            Already know
          </button>
        )}
        {w.status !== "learned" && w.status !== "suggested" && (
          <button className="btn btn--ghost btn--sm" onClick={() => onStatus(w.word, "learned")}>
            Mark learned
          </button>
        )}
        {w.status !== "dismissed" && (
          <button className="btn btn--ghost btn--sm" onClick={() => onStatus(w.word, "dismissed")}>
            Dismiss
          </button>
        )}
      </div>
    </div>
  );
}

export function Vocabulary() {
  const [tab, setTab] = useState<"discover" | "saved" | "report">("discover");
  const [settingsQ, reloadSettings] = useCore(() => core.getSettings(), []);
  const [wordsQ, reloadWords] = useCore(() => core.vocabList(), []);
  const [reportQ, reloadReport] = useCore(() => core.vocabReport(), []);
  const [dictsQ, reloadDicts] = useCore(() => core.vocabDictionaries(), []);
  const [busy, setBusy] = useState(false);
  const [query, setQuery] = useState("");
  const [confirmDelete, setConfirmDelete] = useState(false);

  const s = settingsQ.status === "ok" ? settingsQ.data : null;

  const updateSetting = (patch: Partial<Settings>) =>
    core.updateSettings(patch).then(() => reloadSettings(), (e) => toast(errorText(e), "error"));

  const discover = () => {
    if (busy) return;
    setBusy(true);
    core.vocabDiscover().then(
      (list) => {
        setBusy(false);
        reloadWords();
        reloadReport();
        toast(list.length > 0 ? `Found ${list.length} suggestion(s)` : "No new suggestions yet — dictate more first");
      },
      (e) => {
        setBusy(false);
        toast(errorText(e), "error");
      },
    );
  };

  const setStatus = (word: string, status: VocabWord["status"]) => {
    core.vocabSetStatus(word, status).then(
      () => reloadWords(),
      (e) => toast(errorText(e), "error"),
    );
  };

  const deleteProfile = () => {
    core.vocabDeleteProfile().then(
      () => {
        setConfirmDelete(false);
        setQuery("");
        reloadWords();
        reloadReport();
        toast("Vocabulary profile deleted");
      },
      (e) => toast(errorText(e), "error"),
    );
  };

  return (
    <div className="page">
      <div className="page__head row-between" style={{ alignItems: "flex-end" }}>
        <div>
          <h1>Word Coach</h1>
          <p className="sub">Vocabulary suggestions and speech habits from your local transcripts.</p>
        </div>
        <div className="actions">
          <button className="btn btn--primary btn--sm" disabled={busy || s?.vocabPaused} onClick={discover}>
            {busy ? "Analyzing…" : "Discover words"}
          </button>
        </div>
      </div>

      {s && (
        <div className="group" style={{ marginBottom: 18 }}>
          <div className="field">
            <span className="field__label">
              <span>Register</span>
              <span className="field__hint">Tone and precision level for suggestions</span>
            </span>
            <span className="field__control">
              <Select
                label="Vocabulary register"
                value={s.vocabRegister}
                onChange={(v) => updateSetting({ vocabRegister: v as Settings["vocabRegister"] })}
                options={REGISTERS.map(([value, label]) => ({ value, label }))}
              />
            </span>
          </div>
          <div className="field">
            <span className="field__label">
              <span>Pause analysis</span>
              <span className="field__hint">Stop reading retained transcripts for word suggestions</span>
            </span>
            <span className="field__control">
              <Switch
                label="Pause analysis"
                checked={s.vocabPaused}
                onChange={(v) => updateSetting({ vocabPaused: v })}
              />
            </span>
          </div>
          <div className="field">
            <span className="field__label">
              <span>Local word lists</span>
              <span className="field__hint">
                {dictsQ.status === "ok" && dictsQ.data.length > 0
                  ? `${dictsQ.data.map((d) => `${d.fileName} (${d.entryCount})`).join(", ")}`
                  : "Using built-in seed. Drop .json or .tsv word lists into the dictionaries folder to expand."}
              </span>
            </span>
            <span className="field__control">
              <button
                className="btn btn--ghost btn--sm"
                onClick={() => core.openDictionaryFolder().catch((e) => toast(errorText(e), "error"))}
              >
                Open folder
              </button>
              <button className="btn btn--ghost btn--sm" onClick={reloadDicts}>
                Rescan
              </button>
            </span>
          </div>
        </div>
      )}

      <div className="row-between" style={{ marginBottom: 14 }}>
        <div className="actions">
          <button className={`btn btn--sm ${tab === "discover" ? "btn--primary" : "btn--ghost"}`} onClick={() => setTab("discover")}>
            Suggested
          </button>
          <button className={`btn btn--sm ${tab === "saved" ? "btn--primary" : "btn--ghost"}`} onClick={() => setTab("saved")}>
            Saved & Practice
          </button>
          <button className={`btn btn--sm ${tab === "report" ? "btn--primary" : "btn--ghost"}`} onClick={() => setTab("report")}>
            Speech report
          </button>
        </div>
        {confirmDelete ? (
          <div className="actions">
            <button className="btn btn--danger btn--sm" onClick={deleteProfile}>Confirm delete</button>
            <button className="btn btn--ghost btn--sm" onClick={() => setConfirmDelete(false)}>Cancel</button>
          </div>
        ) : (
          <button className="btn btn--ghost btn--sm" onClick={() => setConfirmDelete(true)}>
            Delete profile
          </button>
        )}
      </div>

      {tab !== "report" && (
        <Gate q={wordsQ}>
          {(words) => {
            const filtered = words
              .filter((w) =>
                tab === "discover"
                  ? w.status === "suggested"
                  : matchesSavedTab(w.status),
              )
              .filter((w) => {
                const q = query.trim().toLowerCase();
                return !q || w.word.toLowerCase().includes(q) || w.definition.toLowerCase().includes(q);
              });
            return (
              <>
                <input
                  className="input search"
                  style={{ marginBottom: 14 }}
                  placeholder="Filter words"
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                />
                {filtered.length === 0 ? (
                  <div className="empty">
                    {tab === "discover"
                      ? "Click Discover words to scan your local transcripts."
                      : "No saved words yet."}
                  </div>
                ) : (
                  filtered.map((w) => <WordCard key={w.word} w={w} onStatus={setStatus} />)
                )}
              </>
            );
          }}
        </Gate>
      )}

      {tab === "report" && (
        <Gate q={reportQ}>
          {(r) => (
            <>
              <div className="stats" style={{ marginBottom: 14 }}>
                <div className="stat">
                  <div className="stat__value">{r.totalWords}</div>
                  <div className="stat__label">Words analyzed ({r.transcriptsAnalyzed} clips)</div>
                </div>
                <div className="stat">
                  <div className="stat__value">{r.uniqueWords}</div>
                  <div className="stat__label">Unique words</div>
                </div>
                <div className="stat">
                  <div className="stat__value">{r.typeTokenRatio.toFixed(2)}</div>
                  <div className="stat__label">Lexical diversity</div>
                </div>
              </div>
              <p className="faint small" style={{ margin: "0 0 16px" }}>
                Formula: {r.diversityFormula}. Avg sentence length: {r.avgSentenceWords} words ({r.minSentenceWords}–{r.maxSentenceWords}). Not a measure of intelligence or fluency.
              </p>
              <div className="tiles">
                <div className="tile">
                  <div className="tile__label">Vague words</div>
                  {r.vagueWords.length === 0 ? (
                    <span className="faint small">None flagged</span>
                  ) : (
                    <div className="actions" style={{ marginTop: 6 }}>
                      {r.vagueWords.map((i) => <span key={i.term} className="tag">{i.term} · {i.count}</span>)}
                    </div>
                  )}
                </div>
                <div className="tile">
                  <div className="tile__label">Fillers & habits</div>
                  {r.fillers.length === 0 ? (
                    <span className="faint small">None flagged</span>
                  ) : (
                    <div className="actions" style={{ marginTop: 6 }}>
                      {r.fillers.map((i) => <span key={i.term} className="tag">{i.term} · {i.count}</span>)}
                    </div>
                  )}
                </div>
                <div className="tile" style={{ gridColumn: "1 / -1" }}>
                  <div className="tile__label">Repeated phrases</div>
                  {r.repeatedPhrases.length === 0 ? (
                    <span className="faint small">None repeated yet</span>
                  ) : (
                    <div className="actions" style={{ marginTop: 6 }}>
                      {r.repeatedPhrases.map((i) => <span key={i.term} className="tag">{i.term} · {i.count}</span>)}
                    </div>
                  )}
                </div>
              </div>
            </>
          )}
        </Gate>
      )}
    </div>
  );
}

function matchesSavedTab(status: VocabWord["status"]): boolean {
  return status === "saved" || status === "practiced" || status === "learned" || status === "known";
}
