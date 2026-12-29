// Frameless window chrome: drag region, brand, and window buttons. Close hides the
// window to the tray (core setting), so shortcuts keep working.
import { useEffect, useState } from "react";
import { isTauri } from "../ipc/bridge";
import { BrandMark } from "./BrandMark";
import { GlyphClose, GlyphMaximize, GlyphMinimize, GlyphRestore } from "./Icons";

let windowPromise: Promise<ReturnType<typeof import("@tauri-apps/api/window")["getCurrentWindow"]>> | null = null;
function win() {
  if (!windowPromise) {
    windowPromise = import("@tauri-apps/api/window").then((m) => m.getCurrentWindow());
  }
  return windowPromise;
}

export function TitleBar() {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    if (!isTauri()) return;
    let unlisten: (() => void) | null = null;
    let disposed = false;
    win().then(async (w) => {
      if (disposed) return;
      setMaximized(await w.isMaximized());
      const off = await w.onResized(async () => setMaximized(await w.isMaximized()));
      // The effect can be torn down while the listener is still being registered.
      if (disposed) off();
      else unlisten = off;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  return (
    <header className="titlebar">
      <div className="titlebar__brand">
        <BrandMark size={20} />
        Voxelle
      </div>
      <div className="titlebar__drag" data-tauri-drag-region onDoubleClick={() => win().then((w) => w.toggleMaximize())} />
      {isTauri() && (
        <div className="winbtns">
          <button className="winbtn" aria-label="Minimize" onClick={() => win().then((w) => w.minimize())}>
            <GlyphMinimize />
          </button>
          <button
            className="winbtn"
            aria-label={maximized ? "Restore" : "Maximize"}
            onClick={() => win().then((w) => w.toggleMaximize())}
          >
            {maximized ? <GlyphRestore /> : <GlyphMaximize />}
          </button>
          <button className="winbtn winbtn--close" aria-label="Close" onClick={() => win().then((w) => w.close())}>
            <GlyphClose />
          </button>
        </div>
      )}
    </header>
  );
}
