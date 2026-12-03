import { useState, useEffect, type ReactNode } from "react";
import { core, onAudioDevicesChanged } from "../ipc/bridge";
import type { Settings as SettingsT } from "../ipc/types";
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
  const [devices, reloadDevices] = useCore(() => core.listInputDevices(), []);

  useEffect(() => {
    let disposed = false;
    let unsub: (() => void) | undefined;
    onAudioDevicesChanged(() => {
      if (!disposed) reloadDevices();
    }).then((fn) => {
      if (disposed) fn();
      else unsub = fn;
    });

    const onFocus = () => reloadDevices();
    const media = typeof navigator !== "undefined" ? navigator.mediaDevices : null;
    media?.addEventListener?.("devicechange", onFocus);
    window.addEventListener("focus", onFocus);

    return () => {
      disposed = true;
      unsub?.();
      media?.removeEventListener?.("devicechange", onFocus);
      window.removeEventListener("focus", onFocus);
    };
  }, [reloadDevices]);

  /** Shortcut saves: the recorder dialog shows a refusal itself. */
  const saveShortcut = (patch: Partial<SettingsT>) => core.updateSettings(patch).then(setS);
  const save = (patch: Partial<SettingsT>) => {
    core.updateSettings(patch).then(setS, (e) => toast(`Not saved: ${errorText(e)}`, "error"));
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
          <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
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
        <Row label="Use GPU" hint="Faster transcription when supported; falls back to CPU automatically">
          <Switch label="Use GPU" checked={s.preferGpu} onChange={(v) => save({ preferGpu: v })} />
        </Row>
      </div>

      <div className="group__title">Privacy & App</div>
      <div className="group">
        <Row label="Save history" hint="Store transcripts locally on this device">
          <Switch label="Save history" checked={s.storeTranscripts} onChange={(v) => save({ storeTranscripts: v })} />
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
