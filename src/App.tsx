import { useEffect } from "react";
import { TitleBar } from "./components/TitleBar";
import { Sidebar } from "./components/Sidebar";
import { useAppStore } from "./state/store";
import { onDictationResult, onSessionUpdate } from "./ipc/bridge";
import { Dashboard } from "./sections/Dashboard";
import { History } from "./sections/History";
import { ModelManager } from "./sections/ModelManager";
import { Settings } from "./sections/Settings";
import { Stats } from "./sections/Stats";
import { Toasts } from "./components/Toasts";
import { Planned } from "./sections/Planned";

const PLANNED_NOTES: Record<string, string> = {
  translation: "Translate spoken dictation locally into another language.",
  vocabulary: "Word suggestions from your transcripts, local word lists, and local LLM.",
  assistant: "Local LLM cleanup, voice assistant, and MCP server.",
};

export default function App() {
  const section = useAppStore((s) => s.section);
  const setSnapshot = useAppStore((s) => s.setSnapshot);
  const setLastResult = useAppStore((s) => s.setLastResult);

  useEffect(() => {
    // Subscribing is async: if cleanup runs first (React StrictMode mounts twice), unsubscribe as
    // soon as the subscription lands, or every result would arrive twice.
    let disposed = false;
    const unsubs: Array<() => void> = [];
    const keep = (fn: () => void) => (disposed ? fn() : unsubs.push(fn));
    onSessionUpdate(setSnapshot).then(keep);
    onDictationResult(setLastResult).then(keep);
    return () => {
      disposed = true;
      unsubs.forEach((u) => u());
    };
  }, [setSnapshot, setLastResult]);

  return (
    <div className="app">
      <TitleBar />
      <Sidebar />
      <main className="main">
        {section === "dashboard" && <Dashboard />}
        {section === "history" && <History />}
        {section === "stats" && <Stats />}
        {section === "models" && <ModelManager />}
        {section === "settings" && <Settings />}
        {section === "translation" && <Planned title="Translation" note={PLANNED_NOTES.translation} />}
        {section === "vocabulary" && <Planned title="Word Coach" note={PLANNED_NOTES.vocabulary} />}
        {section === "assistant" && <Planned title="Assistant & MCP" note={PLANNED_NOTES.assistant} />}
      </main>
      <Toasts />
    </div>
  );
}
