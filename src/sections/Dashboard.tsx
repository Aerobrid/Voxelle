import { useEffect, useRef, useState } from "react";
import { core } from "../ipc/bridge";
import { canCancel, canStart, canStop } from "../ipc/transitions";
import type { DictationResult } from "../ipc/types";
import { toast, useAppStore } from "../state/store";
import { errorText, useCore } from "../state/useCore";
import { wordsPerMinute } from "../state/derive";
import { VoiceOrb } from "../components/VoiceOrb";
import { KeyChips } from "../components/ShortcutRecorder";
import { IconCopy } from "../components/Icons";

const OUTCOME_TEXT: Record<string, string> = {
  inserted: "Inserted",
  "copied-only": "Copied — press Ctrl+V",
  failed: "Not inserted",
};

function LastResult({ result, onStats }: { result: DictationResult; onStats: () => void }) {
  const savedText = result.editedText ?? result.transcript;
  const [text, setText] = useState(savedText);
  const aiBusy = useAppStore((s) => s.cleanupBusy);
  const runAiRewrite = useAppStore((s) => s.runAiRewrite);
  const applyCleanupEdit = useAppStore((s) => s.applyCleanupEdit);
  useEffect(() => setText(result.editedText ?? result.transcript), [result]);

  const edited = text !== result.transcript;
  const dirty = text !== savedText;
  const copy = () =>
    core.copyText(text).then(
      () => toast("Copied"),
      (e) => toast(errorText(e), "error"),
    );
  const saveEdit = () => {
    if (!result.historyId || !dirty) return;
    core.setHistoryEdit(result.historyId, text).then(
      (entry) => {
        applyCleanupEdit(result.historyId, entry.editedText);
        toast("Edit saved to History");
      },
      (e) => toast(errorText(e), "error"),
    );
  };
  const aiRewrite = (action: string) => runAiRewrite(result.historyId, result.transcript, action);

  return (
    <section className="section">
      <div className="section__head">
        <h2>Last dictation</h2>
        <span className={`outcome outcome--${result.insert.outcome}`}>
          <span className="dot dot--current" />
          {OUTCOME_TEXT[result.insert.outcome] ?? result.insert.outcome}
        </span>
      </div>
      <div className="card">
        {result.insert.message && <p className="muted small card__note">{result.insert.message}</p>}
        <textarea
          className="transcript-edit"
          value={text}
          onChange={(e) => setText(e.target.value)}
          rows={3}
          aria-label="Transcript (editable)"
          spellCheck
        />
        <div className="actions">
          <button className="btn btn--sm" onClick={copy}>
            <IconCopy />
            {edited ? "Copy edited" : "Copy"}
          </button>
          {dirty && result.historyId && (
            <button className="btn btn--sm" onClick={saveEdit}>
              Save edit
            </button>
          )}
          {aiBusy ? (
            <button className="btn btn--ghost btn--sm" onClick={() => core.cancelLlm()}>
              Cancel AI
            </button>
          ) : (
            <>
              <button className="btn btn--ghost btn--sm" onClick={() => aiRewrite("light")}>Clean up</button>
              <button className="btn btn--ghost btn--sm" onClick={() => aiRewrite("concise")}>Concise</button>
              <button className="btn btn--ghost btn--sm" onClick={() => aiRewrite("professional")}>Pro</button>
            </>
          )}
          {edited && (
            <button className="btn btn--ghost btn--sm" onClick={() => setText(result.transcript)}>
              Original
            </button>
          )}
          <span className="actions__spacer" />
          <button className="link link--quiet small" onClick={onStats}>
            Timings
          </button>
        </div>
      </div>
    </section>
  );
}

function heroTitle(state: string, micReady: boolean): string {
  switch (state) {
    case "recording":
      return micReady ? "Listening…" : "Starting mic…";
    case "processing":
      return "Transcribing…";
    case "inserting":
      return "Inserting…";
    default:
      return "Ready";
  }
}

/** Narrow subscription so only the timer text updates while recording (not the entire Dashboard). */
function RecordingTimer() {
  const tenths = useAppStore((st) => Math.floor(st.snapshot.elapsedMs / 100));
  return <span className="mono">{(tenths / 10).toFixed(1)} s</span>;
}

function startOfLocalDayIso(): string {
  const now = new Date();
  return new Date(now.getFullYear(), now.getMonth(), now.getDate()).toISOString();
}

export function Dashboard() {
  const s = useAppStore((st) => st.snapshot.state);
  const micReady = useAppStore((st) => st.snapshot.micReady);
  const snapMessage = useAppStore((st) => st.snapshot.message);
  const generation = useAppStore((st) => st.snapshot.generation);
  const coreConnected = useAppStore((st) => st.coreConnected);
  const lastResult = useAppStore((st) => st.lastResult);
  const setSection = useAppStore((st) => st.setSection);
  const [settingsQ] = useCore(() => core.getSettings(), []);
  const [modelsQ] = useCore(() => core.listModels(), []);
  const [summaryQ] = useCore(() => core.getDashboardSummary(startOfLocalDayIso(), 3), [lastResult]);
  const [error, setError] = useState<string | null>(null);
  const orbRef = useRef<HTMLButtonElement>(null);

  // Clear stale UI errors when a new session starts (including via global hotkey).
  useEffect(() => {
    setError(null);
  }, [generation]);

  const run = (p: Promise<unknown>) => {
    setError(null);
    p.catch((e) => {
      const msg = errorText(e);
      if (msg !== "cancelled") setError(msg);
    });
  };

  const selected = modelsQ.status === "ok" ? modelsQ.data.find((m) => m.selected) : undefined;
  const anyInstalled = modelsQ.status === "ok" && modelsQ.data.some((m) => m.installed);
  const stats = summaryQ.status === "ok" ? summaryQ.data : null;
  const settings = settingsQ.status === "ok" ? settingsQ.data : null;
  const pace = stats ? wordsPerMinute(stats.words, stats.audioMs) : null;

  const orbClick = () => {
    if (canStop(s)) run(core.stopDictation());
    else if (canStart(s)) run(core.startDictation());
  };

  // In-app Enter (start/stop) and Esc (cancel) when Home is active and not typing in an input.
  useEffect(() => {
    if (!coreConnected) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.repeat) return;
      if (e.key === "Escape" && canCancel(s)) {
        e.preventDefault();
        run(core.cancelDictation());
        return;
      }
      if (e.key === "Enter" && !e.ctrlKey && !e.altKey && !e.metaKey) {
        const active = document.activeElement;
        const tag = active?.tagName;
        if (tag === "TEXTAREA" || tag === "INPUT" || tag === "SELECT" || tag === "A") return;
        if (tag === "BUTTON" && active !== orbRef.current) return;
        // Native button activation already handles Enter when the orb itself is focused.
        if (active === orbRef.current) return;
        if (canStop(s)) {
          e.preventDefault();
          run(core.stopDictation());
        } else if (canStart(s)) {
          e.preventDefault();
          run(core.startDictation());
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [coreConnected, s]);

  return (
    <div className="page">
      {coreConnected && modelsQ.status === "ok" && !selected && (
        <div className="notice notice--warn">
          {anyInstalled ? "No speech model selected. " : "No speech model installed yet. "}
          <button className="link" onClick={() => setSection("models")}>
            Open Models
          </button>
        </div>
      )}
      {!coreConnected && (
        <div className="notice">
          Preview mode — desktop core disconnected.
        </div>
      )}

      <div className="hero">
        <VoiceOrb
          buttonRef={orbRef}
          state={s}
          micReady={micReady}
          disabled={!coreConnected || !(canStart(s) || canStop(s))}
          onClick={orbClick}
          label={canStop(s) ? "Stop and transcribe" : "Start dictation"}
        />
        <div className="hero__title">{heroTitle(s, micReady)}</div>
        {s === "recording" ? (
          <p className="hero__hint">
            <RecordingTimer />
            <button className="btn btn--ghost btn--sm" disabled={!canCancel(s)} onClick={() => run(core.cancelDictation())}>
              Cancel
            </button>
          </p>
        ) : settings ? (
          <p className="hero__hint">
            {settings.pushToTalkHotkey && (
              <>
                Hold <KeyChips shortcut={settings.pushToTalkHotkey} />
                {settings.toggleHotkey && <span className="faint">·</span>}
              </>
            )}
            {settings.toggleHotkey ? (
              <>Press <KeyChips shortcut={settings.toggleHotkey} /></>
            ) : !settings.pushToTalkHotkey ? (
              <>Click the orb or set a shortcut in Settings</>
            ) : null}
          </p>
        ) : null}
        {snapMessage && (
          <p className={`hero__msg ${s === "failed" ? "error" : "muted"}`}>{snapMessage}</p>
        )}
        {error && error !== snapMessage && <p className="hero__msg error">{error}</p>}
      </div>

      <div className="stats">
        <div className="stat">
          <div className="stat__value">{stats ? stats.words : "—"}</div>
          <div className="stat__label">Words today</div>
        </div>
        <div className="stat">
          <div className="stat__value">{stats ? stats.dictations : "—"}</div>
          <div className="stat__label">Dictations</div>
        </div>
        <div className="stat">
          <div className="stat__value">{pace ?? "—"}</div>
          <div className="stat__label">WPM</div>
        </div>
      </div>

      {lastResult && <LastResult result={lastResult} onStats={() => setSection("stats")} />}

      {stats && stats.recent.length > 0 && !lastResult && (
        <section className="section">
          <div className="section__head">
            <h2>Recent</h2>
            <button className="link link--quiet small" onClick={() => setSection("history")}>
              View all
            </button>
          </div>
          {stats.recent.map((e) => (
            <div className="entry entry--compact" key={e.id}>
              <span className="entry__time">
                {new Date(e.createdAt).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" })}
              </span>
              <p className="entry__text">{e.editedText ?? e.rawTranscript}</p>
            </div>
          ))}
        </section>
      )}
    </div>
  );
}
