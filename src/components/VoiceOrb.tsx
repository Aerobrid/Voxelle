// The Home screen's focal control: a round button whose waveform bars follow the real microphone
// level while recording (no decorative fake motion), ringed by the brand gradient.
import { useEffect, useState, type Ref } from "react";
import type { SessionState } from "../ipc/types";
import { useAppStore } from "../state/store";

const BARS = 5;
/** Resting silhouette: the logo's symmetric waveform. */
const REST = [0.34, 0.62, 0.9, 0.62, 0.34];

export function VoiceOrb({
  state,
  micReady,
  disabled,
  onClick,
  label,
  buttonRef,
}: {
  state: SessionState;
  micReady: boolean;
  disabled: boolean;
  onClick: () => void;
  label: string;
  buttonRef?: Ref<HTMLButtonElement>;
}) {
  const recording = state === "recording";
  const [bars, setBars] = useState(REST);

  useEffect(() => {
    if (!recording) {
      setBars(REST);
      return;
    }
    // Read live level directly from the store so the parent Dashboard doesn't re-render on every
    // audio level update.
    const id = window.setInterval(() => {
      const snap = useAppStore.getState().snapshot;
      const l = snap.state === "recording" && snap.micReady ? snap.level : 0;
      // Variation scales with the level: silence holds still.
      const t = Date.now() / 140;
      setBars(REST.map((r, i) => Math.max(0.16, Math.min(1, r * (0.35 + l * 1.6) * (1 + l * 0.6 * Math.sin(t + i * 1.7))))));
    }, 70);
    return () => window.clearInterval(id);
  }, [recording]);

  const mod =
    state === "recording"
      ? micReady
        ? " orb--recording"
        : " orb--recording orb--warming"
      : state === "processing" || state === "inserting"
        ? " orb--processing"
        : "";

  return (
    <button
      ref={buttonRef}
      type="button"
      className={`orb${mod}`}
      disabled={disabled}
      onClick={onClick}
      aria-label={label}
      title={label}
    >
      <span className="orb__bars" aria-hidden>
        {bars.slice(0, BARS).map((h, i) => (
          <span key={i} className="orb__bar" style={{ transform: `scaleY(${h})` }} />
        ))}
      </span>
    </button>
  );
}
