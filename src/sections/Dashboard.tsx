import { useEffect, useRef, useState } from "react";
import { core, onCleanupResult } from "../ipc/bridge";
import { canCancel, canStart, canStop } from "../ipc/transitions";
import type { DictationResult } from "../ipc/types";
import { toast, useAppStore } from "../state/store";
import { errorText, useCore } from "../state/useCore";
import { todayStats, wordsPerMinute } from "../state/derive";
import { VoiceOrb } from "../components/VoiceOrb";
import { KeyChips } from "../components/ShortcutRecorder";
import { IconCopy } from "../components/Icons";

const OUTCOME_TEXT: Record<string, string> = {
  inserted: "Inserted",
  "copied-only": "Copied — press Ctrl+V",
  failed: "Not inserted",
};

function LastResult({ result, onStats }: { result: DictationResult; onStats: () => void }) {
  const initial = result.editedText ?? result.transcript;
  const [text, setText] = useState(initial);
  const [aiBusy, setAiBusy] = useState(false);
  useEffect(() => setText(result.editedText ?? result.transcript), [result]);

  useEffect(() => {
    let disposed = false;
    let unsub: (() => void) | undefined;
    onCleanupResult((ev) => {
      if (!disposed && ev.historyId === result.historyId) {
        setText(ev.editedText);
      }
    }).then((fn) => {
      if (disposed) fn();
      else unsub = fn;
    });
    return () => {
      disposed = true;
      unsub?.();
    };
  }, [result.historyId]);

  const edited = text !== result.transcript;
  const copy = () =>
    core.copyText(text).then(
      () => toast("Copied"),
      (e) => toast(errorText(e), "error"),
    );
  const saveEdit = () => {
    if (!result.historyId) return;
    core.setHistoryEdit(result.historyId, text).then(
      () => toast("Saved"),
      (e) => toast(errorText(e), "error"),
    );
  };
  const aiRewrite = (action: string) => {
    if (aiBusy) return;
    setAiBusy(true);
    core.runCleanup(result.historyId, result.transcript, action).then(
      (res) => {
        setAiBusy(false);
        setText(res.text);
        toast(`Rewritten (${res.latencyMs} ms)`);
      },
      (e) => {
        setAiBusy(false);
        const msg = errorText(e);
        if (!msg.toLowerCase().includes("cancelled")) toast(msg, "error");
      },
    );
  };

  return (
    <section className="section">
      <div className="section__head">
        <h2>Last dictation</h2>
        <span className={`outcome outcome--${result.insert.outcome}`}>
          <span className="dot" style={{ background: "currentColor" }} />
          {OUTCOME_TEXT[result.insert.outcome]}
        </span>
      </div>
      <div className="card">
        {result.insert.message && <p className="muted small" style={{ margin: 0 }}>{result.insert.message}</p>}
        <textarea
          className="transcript-edit"
          value={text}
          onChange={(e) => setText(e.target.value)}
          rows={3}
          aria-label="Transcript (editable)"
          spellCheck
        />
        <div className="actions">
          <button className="btn" onClick={copy}>
            <IconCopy />
            {edited ? "Copy edited" : "Copy"}
          </button>
          <button className="btn btn--ghost" onClick={saveEdit} disabled={!edited || !result.historyId}>
            Save
          </button>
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
          <button className="link small" onClick={onStats}>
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

export function Dashboard() {
  const snapshot = useAppStore((s) => s.snapshot);
  const coreConnected = useAppStore((s) => s.coreConnected);
  const lastResult = useAppStore((s) => s.lastResult);
  const setSection = useAppStore((s) => s.setSection);
  const [settingsQ] = useCore(() => core.getSettings(), [snapshot.state === "idle"]);
  const [modelsQ] = useCore(() => core.listModels(), []);
  const [historyQ] = useCore(() => core.getHistory(), [lastResult]);
  const [error, setError] = useState<string | null>(null);
  const orbRef = useRef<HTMLButtonElement>(null);

  const run = (p: Promise<unknown>) => {
    setError(null);
    p.catch((e) => {
      const msg = errorText(e);
      if (msg !== "cancelled") setError(msg);
    });
  };

  const selected = modelsQ.status === "ok" ? modelsQ.data.find((m) => m.selected) : undefined;
  const anyInstalled = modelsQ.status === "ok" && modelsQ.data.some((m) => m.installed);
  const s = snapshot.state;
  const stats = historyQ.status === "ok" ? todayStats(historyQ.data) : null;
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
          snapshot={snapshot}
          disabled={!coreConnected || !(canStart(s) || canStop(s))}
          onClick={orbClick}
          label={canStop(s) ? "Stop and transcribe" : "Start dictation"}
        />
        <div className="hero__title">{heroTitle(s, snapshot.micReady)}</div>
        {s === "recording" ? (
          <p className="hero__hint">
            <span className="mono">{(snapshot.elapsedMs / 1000).toFixed(1)} s</span>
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
        {snapshot.message && <p className="hero__msg muted">{snapshot.message}</p>}
        {error && <p className="hero__msg error">{error}</p>}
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

      {historyQ.status === "ok" && historyQ.data.length > 0 && !lastResult && (
        <section className="section">
          <div className="section__head">
            <h2>Recent</h2>
            <button className="link small" onClick={() => setSection("history")}>
              View all
            </button>
          </div>
          {historyQ.data.slice(0, 3).map((e) => (
            <div className="entry" key={e.id} style={{ gridTemplateColumns: "64px 1fr" }}>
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
