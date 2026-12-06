import { useState } from "react";
import { core } from "../ipc/bridge";
import type { Settings, VocabWord } from "../ipc/types";
import { errorText, useCore } from "../state/useCore";
import { toast } from "../state/store";
import { Gate } from "../components/Gate";
import { Select } from "../components/Select";
import { Switch } from "../components/Switch";

const REGISTERS: Array<[Settings["vocabRegister"], string]> = [
  ["any", "Any register"],
  ["everyday", "Everyday precision"],
  ["academic", "Academic"],
  ["technical", "Technical"],
  ["literary", "Literary"],
  ["historical", "Historical"],
  ["advanced", "Rare & uncommon"],
];

function formatDef(raw: string): string {
  const s = raw.trim();
  if (!s) return "";
  const cap = s.charAt(0).toUpperCase() + s.slice(1);
  return /[.!?]$/.test(cap) ? cap : `${cap}.`;
}


function WordCard({
  w,
  onStatus,
}: {
  w: VocabWord;
  onStatus: (word: string, status: VocabWord["status"]) => void;
}) {
  const rows: Array<{ label: string; text: string; quote?: boolean; primary?: boolean }> = [];
  if (w.definition) rows.push({ label: "Definition", text: formatDef(w.definition), primary: true });
  if (w.originalPhrase) rows.push({ label: "You said", text: w.originalPhrase, quote: true });
  if (w.reason) rows.push({ label: w.originalPhrase ? "Connection" : "Practice", text: w.reason });
  if (w.example) rows.push({ label: w.aiExample ? "AI example" : "Usage example", text: w.example, quote: true });
  if (w.differences) rows.push({ label: "Nuance", text: w.differences });

  const isSaved = matchesSavedTab(w.status);

  return (
    <div className="card">
      <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
        <h2 style={{ margin: 0, fontSize: "16.5px", fontWeight: 600 }}>{w.word}</h2>
        {w.pos && <span className="tag">{w.pos}</span>}
        {w.register && <span className="tag tag--accent">{w.register}</span>}
      </div>
      {rows.length > 0 && (
        <div
          style={{
            marginTop: 10,
            paddingTop: 10,
            borderTop: "1px solid var(--border, rgba(255,255,255,0.08))",
            display: "grid",
            gridTemplateColumns: "88px 1fr",
            gap: "6px 12px",
            alignItems: "baseline",
          }}
        >
          {rows.map((r) => (
            <div key={r.label} style={{ display: "contents" }}>
              <span className="faint small" style={{ fontWeight: 500 }}>{r.label}</span>
              <span className={r.primary ? "" : "muted small"} style={{ lineHeight: 1.45 }}>
                {r.quote ? `“${r.text}”` : r.text}
              </span>
            </div>
          ))}
        </div>
      )}
      <div className="actions" style={{ marginTop: 12 }}>
        {!isSaved && (
          <button className="btn btn--primary btn--sm" onClick={() => onStatus(w.word, "saved")}>
            Save
          </button>
        )}
        {isSaved && (
          <button className="btn btn--sm" onClick={() => onStatus(w.word, "practiced")}>
            {w.practiceCount ? `Used it again (${w.practiceCount})` : "I used this word"}
          </button>
        )}
        <button className="btn btn--ghost btn--sm" onClick={() => onStatus(w.word, "dismissed")}>
          {isSaved ? "Remove" : "Dismiss"}
        </button>
      </div>
    </div>
  );
}

export function Vocabulary() {
  const [tab, setTab] = useState<"discover" | "saved" | "report">("discover");
  const [settingsQ, reloadSettings] = useCore(() => core.getSettings(), []);
  const [wordsQ, reloadWords] = useCore(() => core.vocabList(), []);
  const [reportVersion, setReportVersion] = useState(0);
  const [dictsQ] = useCore(() => core.vocabDictionaries(), []);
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
        setTab("discover");
        setQuery("");
        const related = list.filter((word) => word.originalPhrase).length;
        const practice = list.length - related;
        const summary = [
          related && `${related} from your dictations`,
          practice && `${practice} for general practice`,
        ].filter(Boolean).join(" · ");
        const aiCount = list.filter((word) => word.aiExample).length;
        const aiStatus = aiCount ? ` · ${aiCount} AI examples` : s?.llmModel?.trim() && list.length ? " · AI examples unavailable" : "";
        toast((summary && summary + aiStatus) || "No eligible words left in this batch. A new dictation can open up more suggestions.");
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
        setReportVersion((v) => v + 1);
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
          <p className="sub">Discover fresh thesaurus words for your dictations and general practice. Your local model can add usage examples.</p>
        </div>
        <div className="actions">
          <button className="btn btn--primary btn--sm" disabled={busy || !s || s.vocabPaused} onClick={discover}>
            {busy ? "Analyzing…" : "Discover words"}
          </button>
        </div>
      </div>

      {s && (
        <div className="group" style={{ marginBottom: 18 }}>
          <div className="field">
            <span className="field__label">
              <span>Register</span>
              <span className="field__hint">{s.vocabRegister === "advanced" ? "Words occurring less than once per million in the English frequency data" : "Preferred tone for the next batch"}</span>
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
              <span>Stop analysis</span>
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
              <span>Built-in dictionary</span>
              <span className="field__hint">
                {dictsQ.status === "ok" && dictsQ.data.length > 0
                  ? `${dictsQ.data[0].entryCount.toLocaleString()} English words and thesaurus pairs embedded offline`
                  : "22,000 English words and thesaurus pairs embedded offline"}
              </span>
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
            Saved
          </button>
          <button className={`btn btn--sm ${tab === "report" ? "btn--primary" : "btn--ghost"}`} onClick={() => setTab("report")}>
            Speech report
          </button>
        </div>
        {confirmDelete ? (
          <div className="actions">
            <button className="btn btn--danger btn--sm" disabled={busy} onClick={deleteProfile}>Confirm delete</button>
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
                    {query.trim() ? "No words match your filter." : tab === "discover"
                      ? "Discover words to find a fresh batch from your recent dictations. Save any suggestions you want to keep."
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

      {tab === "report" && <SpeechReport key={reportVersion} />}
    </div>
  );
}

function SpeechReport() {
  const [reportQ] = useCore(() => core.vocabReport(), []);
  return (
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
  );
}

function matchesSavedTab(status: VocabWord["status"]): boolean {
  return status === "saved" || status === "practiced";
}
