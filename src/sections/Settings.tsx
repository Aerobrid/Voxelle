import { useState, useEffect, useRef, type ReactNode } from "react";
import { core, onAudioDevicesChanged } from "../ipc/bridge";
import type { AutostartStatus, Settings as SettingsT } from "../ipc/types";
import { autostartHint, gpuHint } from "../state/derive";
import { errorText, useCore } from "../state/useCore";
import { Gate } from "../components/Gate";
import { ShortcutRecorder } from "../components/ShortcutRecorder";
import { Switch } from "../components/Switch";
import { Select } from "../components/Select";
import { toast } from "../state/store";

/** Matches u32::MAX in the core: keep the mic open until the app quits. */
const KEEP_UNTIL_QUIT = 4294967295;

const LANGUAGES: Array<[string, string]> = [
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

/** One settings row: label + explanation on the left, the control on the right. */
function Row({ label, hint, children }: { label: string; hint?: ReactNode; children: ReactNode }) {
  return (
    <div className="field">
      <span className="field__label">
        <span>{label}</span>
        {hint && <span className="field__hint">{hint}</span>}
      </span>
      <span className="field__control">{children}</span>
    </div>
  );
}

function SettingsForm({ initial }: { initial: SettingsT }) {
  const [s, setS] = useState(initial);
  const lastSaved = useRef(initial);
  const [devices, reloadDevices] = useCore(() => core.listInputDevices(), []);
  const [autostartQ, reloadAutostart] = useCore(() => core.getAutostart(), []);
  const [hardware] = useCore(() => core.hardwareStatus(), []);
  const [autostart, setAutostart] = useState<AutostartStatus | null>(null);
  const [autostartBusy, setAutostartBusy] = useState(false);
  const [llmStatus, setLlmStatus] = useState<{ text: string; isLocal: boolean; models: string[] } | null>(null);

  useEffect(() => {
    let disposed = false;
    let unsub: (() => void) | undefined;
    onAudioDevicesChanged(() => {
      if (!disposed) reloadDevices();
    }).then((fn) => {
      if (disposed) fn();
      else unsub = fn;
    });

    const onDeviceChange = () => reloadDevices();
    const onFocus = () => {
      reloadDevices();
      reloadAutostart(); // Task Manager may have changed it while we were in the background
    };
    const media = typeof navigator !== "undefined" ? navigator.mediaDevices : null;
    media?.addEventListener?.("devicechange", onDeviceChange);
    window.addEventListener("focus", onFocus);

    return () => {
      disposed = true;
      unsub?.();
      media?.removeEventListener?.("devicechange", onDeviceChange);
      window.removeEventListener("focus", onFocus);
    };
  }, [reloadDevices, reloadAutostart]);

  useEffect(() => {
    if (autostartQ.status === "ok") setAutostart(autostartQ.data);
  }, [autostartQ]);

  const toggleAutostart = (enabled: boolean) => {
    setAutostartBusy(true);
    core.setAutostart(enabled).then(
      (next) => {
        setAutostartBusy(false);
        setAutostart(next);
      },
      (e) => {
        setAutostartBusy(false);
        toast(`Not saved: ${errorText(e)}`, "error");
      },
    );
  };

  /** Shortcut saves: the recorder dialog shows a refusal itself. */
  const saveShortcut = (patch: Partial<SettingsT>) =>
    core.updateSettings(patch).then((next) => {
      lastSaved.current = next;
      setS(next);
    });
  const save = (patch: Partial<SettingsT>) => {
    core.updateSettings(patch).then(
      (next) => {
        lastSaved.current = next;
        setS(next);
      },
      (e) => toast(`Not saved: ${errorText(e)}`, "error"),
    );
  };
  const saveIfChanged = <K extends keyof SettingsT>(key: K, value: SettingsT[K]) => {
    if (lastSaved.current[key] !== value) save({ [key]: value } as Partial<SettingsT>);
  };

  const defaultDevice = devices.status === "ok" ? devices.data.find((d) => d.isDefault) : undefined;

  return (
    <>
      <div className="group__title">Shortcuts</div>
      <div className="group">
        <Row label="Push to talk" hint="Hold to talk, release to insert">
          <ShortcutRecorder role="pushToTalk" label="Push to talk" value={s.pushToTalkHotkey} allowClear onSave={(v) => saveShortcut({ pushToTalkHotkey: v })} />
        </Row>
        <Row label="Hands-free" hint="Press to start and stop">
          <ShortcutRecorder role="toggle" label="Hands-free" value={s.toggleHotkey} allowClear onSave={(v) => saveShortcut({ toggleHotkey: v })} />
        </Row>
        <Row label="Cancel" hint="Active only while dictating">
          <ShortcutRecorder role="cancel" label="Cancel" value={s.cancelHotkey} allowClear onSave={(v) => saveShortcut({ cancelHotkey: v })} />
        </Row>
      </div>

      <div className="group__title">Microphone</div>
      <div className="group">
        <Row label="Input device" hint={devices.status === "error" ? <span className="error">{devices.error}</span> : undefined}>
          <div className="field__inline">
            <Select
              label="Input device"
              value={s.inputDeviceId ?? ""}
              onChange={(v) => save({ inputDeviceId: v || null })}
              options={[
                { value: "", label: defaultDevice ? `System default (${defaultDevice.name})` : "System default" },
                ...(devices.status === "ok"
                  ? devices.data.map((d) => ({ value: d.id, label: d.name + (d.isDefault ? " (default)" : "") }))
                  : []),
                ...(s.inputDeviceId && devices.status === "ok" && !devices.data.some((d) => d.id === s.inputDeviceId)
                  ? [{ value: s.inputDeviceId, label: "Selected device (disconnected)" }]
                  : []),
              ]}
            />
            <button type="button" className="btn btn--ghost btn--sm" onClick={reloadDevices} title="Rescan audio devices">
              Rescan
            </button>
          </div>
        </Row>
        <Row
          label="Keep mic ready"
          hint="Prevents clipped starts on Bluetooth headsets. Keeps the mic active while idle."
        >
          <Select
            label="Keep mic ready"
            value={String(s.keepMicReadySecs)}
            onChange={(v) => save({ keepMicReadySecs: Number(v) })}
            options={[
              { value: "0", label: "Off" },
              { value: "60", label: "1 minute" },
              { value: "300", label: "5 minutes" },
              { value: "1800", label: "30 minutes" },
              { value: String(KEEP_UNTIL_QUIT), label: "Until quit" },
            ]}
          />
        </Row>
      </div>

      <div className="group__title">Transcription</div>
      <div className="group">
        <Row label="Language">
          <Select
            label="Language"
            value={s.language}
            onChange={(v) => save({ language: v })}
            options={LANGUAGES.map(([value, label]) => ({ value, label }))}
          />
        </Row>
        <Row
          label="Use GPU"
          hint={hardware.status === "ok" ? gpuHint(hardware.data, s.preferGpu) : "Faster transcription when supported; falls back to CPU automatically"}
        >
          <Switch label="Use GPU" checked={s.preferGpu} onChange={(v) => save({ preferGpu: v })} />
        </Row>
        <Row label="Punctuation" hint="Include sentence punctuation">
          <Switch label="Punctuation" checked={s.punctuation} onChange={(v) => save({ punctuation: v })} />
        </Row>
        <Row label="Auto-capitalize" hint="Capitalize the first word of dictations">
          <Switch label="Auto-capitalize" checked={s.autoCapitalize} onChange={(v) => save({ autoCapitalize: v })} />
        </Row>
        <Row label="Remove filler words" hint="Strip um, uh, erm before inserting (raw transcript stays intact)">
          <Switch label="Remove filler words" checked={s.removeFillerWords} onChange={(v) => save({ removeFillerWords: v })} />
        </Row>
      </div>

      <div className="group__title">AI Cleanup (Local LLM)</div>
      <div className="group">
        <Row label="Auto-cleanup mode" hint="Tidies your text with a local AI model before inserting. Your original is always kept.">
          <Select
            label="Auto-cleanup mode"
            value={s.aiCleanupMode}
            onChange={(v) => save({ aiCleanupMode: v as SettingsT["aiCleanupMode"] })}
            options={[
              { value: "off", label: "Off (raw)" },
              { value: "light", label: "Light cleanup" },
              { value: "full", label: "Full polish" },
            ]}
          />
        </Row>
        <Row label="Provider">
          <Select
            label="LLM provider"
            value={s.llmProviderKind}
            onChange={(v) => {
              setLlmStatus(null);
              save({ llmProviderKind: v as SettingsT["llmProviderKind"] });
            }}
            options={[
              { value: "ollama", label: "Ollama" },
              { value: "openai-compat", label: "OpenAI-compatible (llama.cpp)" },
            ]}
          />
        </Row>
        <Row
          label="Endpoint"
          hint={
            <span className={`chip ${llmStatus ? (llmStatus.isLocal ? "chip--local" : "chip--network") : ""}`}>
              {llmStatus ? llmStatus.text : "Loopback URL for local Ollama or llama.cpp"}
            </span>
          }
        >
          <div className="field__inline">
            <input
              className="input mono"
              value={s.llmEndpoint}
              onChange={(e) => {
                setLlmStatus(null);
                setS({ ...s, llmEndpoint: e.target.value });
              }}
              onBlur={() => saveIfChanged("llmEndpoint", s.llmEndpoint)}
              placeholder="http://127.0.0.1:11434"
            />
            <button
              type="button"
              className="btn btn--ghost btn--sm"
              onClick={() => {
                core.updateSettings({ llmEndpoint: s.llmEndpoint, llmProviderKind: s.llmProviderKind })
                  .then((next) => {
                    lastSaved.current = next;
                    setS(next);
                    return core.llmHealth();
                  })
                  .then((h) => {
                    setLlmStatus({
                      isLocal: h.isLocal,
                      models: h.models,
                      text: h.reachable
                        ? `${h.isLocal ? "Local" : "Remote"} · ${h.models.length} model(s)`
                        : `Unavailable (${h.error ?? "unreachable"})`,
                    });
                    if (h.reachable && !s.llmModel && h.models[0]) {
                      save({ llmModel: h.models[0] });
                    }
                  })
                  .catch((e) => toast(errorText(e), "error"));
              }}
            >
              Check
            </button>
          </div>
        </Row>
        <Row label="Model name">
          {llmStatus && llmStatus.models.length > 0 ? (
            <Select
              label="LLM model"
              value={s.llmModel}
              onChange={(v) => save({ llmModel: v })}
              // Keep a saved model the server no longer lists visible instead of showing another.
              options={(s.llmModel && !llmStatus.models.includes(s.llmModel)
                ? [s.llmModel, ...llmStatus.models]
                : llmStatus.models
              ).map((m) => ({ value: m, label: m }))}
            />
          ) : (
            <input
              className="input mono"
              value={s.llmModel}
              onChange={(e) => setS({ ...s, llmModel: e.target.value })}
              onBlur={() => saveIfChanged("llmModel", s.llmModel)}
              placeholder="llama3.2:3b"
            />
          )}
        </Row>
        <Row label="Custom prompt" hint="Optional writing style instruction">
          <input
            className="input"
            value={s.cleanupPrompt}
            onChange={(e) => setS({ ...s, cleanupPrompt: e.target.value })}
            onBlur={() => saveIfChanged("cleanupPrompt", s.cleanupPrompt)}
            placeholder="Keep technical terms verbatim"
          />
        </Row>
      </div>

      <div className="group__title">Privacy & App</div>
      <div className="group">
        <Row
          label="Start at sign-in"
          hint={
            autostart ? (
              autostartHint(autostart)
            ) : autostartQ.status === "error" ? (
              <span className="error">{autostartQ.error}</span>
            ) : undefined
          }
        >
          <Switch
            label="Start at sign-in"
            checked={autostart?.enabled ?? false}
            disabled={!autostart?.supported || autostartBusy}
            onChange={toggleAutostart}
          />
        </Row>
        <Row label="Save history" hint="Store spoken dictations locally on this device">
          <Switch label="Save history" checked={s.storeTranscripts} onChange={(v) => save({ storeTranscripts: v })} />
        </Row>
        <Row label="Save translations to history" hint="Keep voice translations in History (off keeps Word Coach focused on your speech)">
          <Switch
            label="Save translations to history"
            checked={s.saveTranslationsInHistory}
            onChange={(v) => save({ saveTranslationsInHistory: v })}
          />
        </Row>
        <Row label="Save AI rewrites to history" hint="Save Clean up / Concise / Pro rewrites into History entries">
          <Switch
            label="Save AI rewrites to history"
            checked={s.saveAiEditsInHistory}
            onChange={(v) => save({ saveAiEditsInHistory: v })}
          />
        </Row>
        <Row label="Keep in tray on close" hint="Keep shortcuts active after closing the window">
          <Switch label="Keep in tray on close" checked={s.closeToTray} onChange={(v) => save({ closeToTray: v })} />
        </Row>
      </div>
    </>
  );
}

export function Settings() {
  const [q] = useCore(() => core.getSettings(), []);
  return (
    <div className="page">
      <div className="page__head">
        <h1>Settings</h1>
      </div>
      <Gate q={q}>{(s) => <SettingsForm initial={s} />}</Gate>
    </div>
  );
}
