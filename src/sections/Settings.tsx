import { useState, useEffect, type ReactNode } from "react";
import { core } from "../ipc/bridge";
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
  ["auto", "Detect automatically"],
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

/** One settings row: label + explanation on the left, the control on the right. Not a <label>,
 *  so rows with several buttons never forward clicks to the first one. */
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

function Planned({ label, hint }: { label: string; hint: string }) {
  return (
    <Row label={label} hint={hint}>
      <span className="tag tag--soon">planned</span>
    </Row>
  );
}

function SettingsForm({ initial }: { initial: SettingsT }) {
  const [s, setS] = useState(initial);
  const [devices, reloadDevices] = useCore(() => core.listInputDevices(), []);

  // Native OS devicechange listener (interrupt-driven via Windows Core Audio / WASAPI)
  useEffect(() => {
    const onDeviceChange = () => reloadDevices();
    const media = typeof navigator !== "undefined" ? navigator.mediaDevices : null;
    if (media?.addEventListener) {
      media.addEventListener("devicechange", onDeviceChange);
    }
    window.addEventListener("focus", onDeviceChange);
    return () => {
      if (media?.removeEventListener) {
        media.removeEventListener("devicechange", onDeviceChange);
      }
      window.removeEventListener("focus", onDeviceChange);
    };
  }, [reloadDevices]);

  /** Shortcut saves: the recorder dialog shows a refusal itself. */
  const saveShortcut = (patch: Partial<SettingsT>) => core.updateSettings(patch).then(setS);
  const save = (patch: Partial<SettingsT>) => {
    core.updateSettings(patch).then(setS, (e) => toast(`Not saved: ${errorText(e)}`, "error"));
  };

  return (
    <>

      <div className="group__title">Shortcuts</div>
      <div className="group">
        <Row label="Push to talk" hint="Hold to dictate, release to insert">
          <ShortcutRecorder role="pushToTalk" label="Push to talk" value={s.pushToTalkHotkey} allowClear onSave={(v) => saveShortcut({ pushToTalkHotkey: v })} />
        </Row>
        <Row label="Hands-free" hint="Press once to start, again to stop">
          <ShortcutRecorder role="toggle" label="Hands-free" value={s.toggleHotkey} allowClear onSave={(v) => saveShortcut({ toggleHotkey: v })} />
        </Row>
        <Row label="Cancel" hint="Only while dictating — otherwise the key works as usual">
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
                { value: "", label: "System default" },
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
          label="Keep microphone ready"
          hint="Use this if your first words get cut off (common with Bluetooth headsets). While ready, Windows shows the mic as in use and Bluetooth audio drops to call quality. Nothing is recorded until you dictate."
        >
          <Select
            label="Keep microphone ready"
            value={String(s.keepMicReadySecs)}
            onChange={(v) => save({ keepMicReadySecs: Number(v) })}
            options={[
              { value: "0", label: "Off" },
              { value: "60", label: "For 1 minute" },
              { value: "300", label: "For 5 minutes" },
              { value: "1800", label: "For 30 minutes" },
              { value: String(KEEP_UNTIL_QUIT), label: "Until Voxelle quits" },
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
        <Row label="Use the GPU" hint="Much faster when available. Falls back to the CPU automatically.">
          <Switch label="Use the GPU" checked={s.preferGpu} onChange={(v) => save({ preferGpu: v })} />
        </Row>
        <Planned label="Punctuation & capitalization" hint="Automatic for now; controls come later" />
        <Planned label="Remove filler words" hint="Optional cleanup, off by default" />
      </div>

      <div className="group__title">History</div>
      <div className="group">
        <Row label="Save transcript history" hint="When off, transcripts are typed directly and never stored to disk">
          <Switch label="Save transcript history" checked={s.storeTranscripts} onChange={(v) => save({ storeTranscripts: v })} />
        </Row>
      </div>

      <div className="group__title">App</div>
      <div className="group">
        <Row label="Keep running in the tray when closed" hint="Shortcuts keep working with the window closed. Quit from the tray icon.">
          <Switch label="Keep running in the tray" checked={s.closeToTray} onChange={(v) => save({ closeToTray: v })} />
        </Row>
        <Planned label="Start Voxelle when I sign in" hint="Coming soon" />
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
