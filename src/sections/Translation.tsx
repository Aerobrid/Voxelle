import { useEffect, useState } from "react";
import { core, onTranslationResult } from "../ipc/bridge";
import type { Settings, TranslationOutput } from "../ipc/types";
import { canStart, canStop } from "../ipc/transitions";
import { errorText, useCore } from "../state/useCore";
import { toast, useAppStore } from "../state/store";
import { Gate } from "../components/Gate";
import { Select } from "../components/Select";
import { ShortcutRecorder } from "../components/ShortcutRecorder";
import { IconCopy } from "../components/Icons";

const SOURCE_LANGS: Array<[string, string]> = [
  ["auto", "Auto-detect"],
  ["en", "English"],
  ["es", "Spanish"],
  ["fr", "French"],
  ["de", "German"],
  ["it", "Italian"],
  ["pt", "Portuguese"],
  ["nl", "Dutch"],
  ["hi", "Hindi"],
  ["gu", "Gujarati"],
  ["ja", "Japanese"],
  ["zh", "Chinese"],
  ["ko", "Korean"],
];

const TARGET_LANGS = SOURCE_LANGS.filter(([c]) => c !== "auto");

function TranslationForm({ initial }: { initial: Settings }) {
  const [s, setS] = useState(initial);
  const [caps] = useCore(() => core.asrCapabilities(), []);
  const snapshot = useAppStore((st) => st.snapshot);
  const [sourceText, setSourceText] = useState("");
  const [output, setOutput] = useState<TranslationOutput | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let disposed = false;
    let unsub: (() => void) | undefined;
    onTranslationResult((res) => {
      if (!disposed) {
        setOutput(res);
        setSourceText(res.sourceText);
      }
    }).then((fn) => {
      if (disposed) fn();
      else unsub = fn;
    });
    return () => {
      disposed = true;
      unsub?.();
    };
  }, []);

  const save = (patch: Partial<Settings>) =>
    core.updateSettings(patch).then(setS, (e) => toast(errorText(e), "error"));
  const saveShortcut = (patch: Partial<Settings>) => core.updateSettings(patch).then(setS);

  const multilingual = caps.status === "ok" ? caps.data.multilingual : false;
  const whisperDirectOk =
    s.translateTargetLang === "en" &&
    multilingual &&
    (s.translateEngine === "auto" || s.translateEngine === "whisper-to-english");
  const llmReady = Boolean(s.llmModel.trim());
  const missingReason = whisperDirectOk
    ? null
    : s.translateEngine === "whisper-to-english" && s.translateTargetLang !== "en"
      ? "Whisper built-in translation only targets English. Switch Engine to Auto or Local LLM."
      : s.translateEngine === "whisper-to-english" && !multilingual
        ? "Selected Whisper model is English-only. Select a multilingual model in Models."
        : !llmReady
          ? "No local LLM model configured for this language pair. Set one in Settings (or target English with a multilingual Whisper model)."
          : null;

  const st = snapshot.state;
  const toggleVoiceTranslate = () => {
    if (canStop(st)) {
      core.stopDictation().catch((e) => {
        const msg = errorText(e);
        if (msg !== "cancelled") toast(msg, "error");
      });
    } else if (canStart(st)) {
      core.startTranslation().catch((e) => toast(errorText(e), "error"));
    }
  };

  const runTextTranslate = () => {
    if (!sourceText.trim() || busy) return;
    setBusy(true);
    core.translateText(sourceText, s.translateSourceLang, s.translateTargetLang).then(
      (res) => {
        setBusy(false);
        setOutput(res);
      },
      (e) => {
        setBusy(false);
        toast(errorText(e), "error");
      },
    );
  };

  return (
    <>
      {missingReason && <div className="notice notice--warn">{missingReason}</div>}

      <div className="group">
        <div className="field">
          <span className="field__label">
            <span>Translation hotkey</span>
            <span className="field__hint">Speak in the source language and insert translated text</span>
          </span>
          <span className="field__control">
            <ShortcutRecorder
              role="translate"
              label="Translation"
              value={s.translateHotkey}
              allowClear
              onSave={(v) => saveShortcut({ translateHotkey: v })}
            />
          </span>
        </div>
        <div className="field">
          <span className="field__label"><span>Speak</span></span>
          <span className="field__control">
            <Select
              label="Source language"
              value={s.translateSourceLang}
              onChange={(v) => save({ translateSourceLang: v })}
              options={SOURCE_LANGS.map(([value, label]) => ({ value, label }))}
            />
          </span>
        </div>
        <div className="field">
          <span className="field__label"><span>Translate to</span></span>
          <span className="field__control">
            <Select
              label="Target language"
              value={s.translateTargetLang}
              onChange={(v) => save({ translateTargetLang: v })}
              options={TARGET_LANGS.map(([value, label]) => ({ value, label }))}
            />
          </span>
        </div>
        <div className="field">
          <span className="field__label">
            <span>Engine</span>
            <span className="field__hint">Whisper translates speech directly to English; other pairs use your local LLM</span>
          </span>
          <span className="field__control">
            <Select
              label="Translation engine"
              value={s.translateEngine}
              onChange={(v) => save({ translateEngine: v as Settings["translateEngine"] })}
              options={[
                { value: "auto", label: "Auto" },
                { value: "whisper-to-english", label: "Whisper → English" },
                { value: "local-llm", label: "Local LLM" },
              ]}
            />
          </span>
        </div>
      </div>

      <section className="section">
        <div className="section__head">
          <h2>Translate</h2>
          <div className="actions">
            <button
              className="btn btn--primary btn--sm"
              disabled={!(canStart(st) || canStop(st))}
              onClick={toggleVoiceTranslate}
            >
              {canStop(st) ? "Stop & translate" : "Speak & translate"}
            </button>
          </div>
        </div>
        <div className="card">
          <textarea
            className="transcript-edit"
            rows={3}
            placeholder="Type or dictate text to translate locally…"
            value={sourceText}
            onChange={(e) => setSourceText(e.target.value)}
            aria-label="Source text"
          />
          <div className="actions">
            <button className="btn btn--sm" disabled={busy || !sourceText.trim()} onClick={runTextTranslate}>
              {busy ? "Translating…" : "Translate text"}
            </button>
            {busy && (
              <button className="btn btn--ghost btn--sm" onClick={() => core.cancelLlm()}>
                Cancel
              </button>
            )}
          </div>
          {output && (
            <div style={{ marginTop: 14, paddingTop: 12, borderTop: "1px solid var(--line)" }}>
              <div className="row-between" style={{ marginBottom: 6 }}>
                <span className={`chip ${output.isLocal ? "chip--local" : "chip--network"}`}>
                  <span className="dot" />
                  {output.isLocal ? "Local" : "Remote"} · {output.engineUsed} · {output.latencyMs} ms
                </span>
                <button
                  className="btn btn--ghost btn--sm"
                  onClick={() => core.copyText(output.translatedText).then(() => toast("Copied"), (e) => toast(errorText(e), "error"))}
                >
                  <IconCopy />
                  Copy
                </button>
              </div>
              <p className="transcript">{output.translatedText}</p>
            </div>
          )}
        </div>
      </section>
    </>
  );
}

export function Translation() {
  const [q] = useCore(() => core.getSettings(), []);
  return (
    <div className="page">
      <div className="page__head">
        <h1>Translation</h1>
        <p className="sub">Local speech and text translation.</p>
      </div>
      <Gate q={q}>{(s) => <TranslationForm initial={s} />}</Gate>
    </div>
  );
}
