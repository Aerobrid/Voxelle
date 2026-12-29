// Always-on-top recording indicator. It never takes focus (the core creates its window
// non-focusable and click-through), so the app being dictated into keeps the cursor.
import { useEffect, useRef, useState } from "react";
import { onSessionUpdate } from "../ipc/bridge";
import type { SessionSnapshot } from "../ipc/types";
import { overlayLabel, BAR_COUNT, nextBars } from "./bars";

export function Overlay() {
  const [snap, setSnap] = useState<SessionSnapshot | null>(null);
  const [bars, setBars] = useState<number[]>(() => Array(BAR_COUNT).fill(0.1));
  const levelRef = useRef(0);

  useEffect(() => {
    let unsub: (() => void) | null = null;
    let disposed = false;
    onSessionUpdate((s) => {
      levelRef.current = s.state === "recording" ? s.level : 0;
      setSnap(s);
    }).then((fn) => {
      // The effect can be torn down while the listener is still being registered.
      if (disposed) fn();
      else unsub = fn;
    });
    return () => {
      disposed = true;
      unsub?.();
    };
  }, []);

  // Scroll a short level history across the bars only while actively recording: keeps CPU at 0%
  // when the overlay is hidden or idle in the tray.
  const isRecording = snap?.state === "recording";
  useEffect(() => {
    if (!isRecording) {
      setBars((b) => (b.every((v) => v <= 0.12) ? b : Array(BAR_COUNT).fill(0.12)));
      return;
    }
    const id = window.setInterval(() => setBars((b) => nextBars(b, levelRef.current)), 60);
    return () => window.clearInterval(id);
  }, [isRecording]);

  if (!snap) return null;
  const label = overlayLabel(snap);
  return (
    <div className={`pill pill--${snap.state}${snap.state === "recording" && !snap.micReady ? " pill--warming" : ""}`} role="status" aria-live="polite">
      <span className="pill__bars" aria-hidden>
        {bars.map((h, i) => (
          <span key={i} className="pill__bar" style={{ transform: `scaleY(${h})` }} />
        ))}
      </span>
      <span className="pill__label">{label}</span>
      {snap.state === "recording" && snap.micReady && (
        <span className="pill__time">{(snap.elapsedMs / 1000).toFixed(0)}s</span>
      )}
    </div>
  );
}
