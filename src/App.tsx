import { useEffect } from "react";
import { TitleBar } from "./components/TitleBar";
import { Sidebar } from "./components/Sidebar";
import { useAppStore } from "./state/store";
import {
  onAssistantVoicePrompt,
  onCleanupResult,
  onDictationResult,
  onSessionUpdate,
  onTranslationResult,
} from "./ipc/bridge";
import { Dashboard } from "./sections/Dashboard";
import { History } from "./sections/History";
import { ModelManager } from "./sections/ModelManager";
import { Settings } from "./sections/Settings";
import { Stats } from "./sections/Stats";
import { Translation } from "./sections/Translation";
import { Vocabulary } from "./sections/Vocabulary";
import { Assistant } from "./sections/Assistant";
import { Snippets } from "./sections/Snippets";
import { Dictionary } from "./sections/Dictionary";
import { Toasts } from "./components/Toasts";

export default function App() {
  const section = useAppStore((s) => s.section);
  const setSnapshot = useAppStore((s) => s.setSnapshot);
  const setLastResult = useAppStore((s) => s.setLastResult);
  const applyCleanupEdit = useAppStore((s) => s.applyCleanupEdit);
  const setLastTranslation = useAppStore((s) => s.setLastTranslation);
  const setTranslationSource = useAppStore((s) => s.setTranslationSource);
  const receiveVoicePrompt = useAppStore((s) => s.receiveVoicePrompt);

  useEffect(() => {
    // Subscribing is async: if cleanup runs first (React StrictMode mounts twice), unsubscribe as
    // soon as the subscription lands, or every result would arrive twice.
    let disposed = false;
    const unsubs: Array<() => void> = [];
    const keep = (fn: () => void) => (disposed ? fn() : unsubs.push(fn));
    onSessionUpdate(setSnapshot).then(keep);
    onDictationResult(setLastResult).then(keep);
    onCleanupResult((ev) => applyCleanupEdit(ev.historyId, ev.editedText)).then(keep);
    onTranslationResult((res) => {
      setLastTranslation(res);
      setTranslationSource(res.sourceText);
    }).then(keep);
    // Listened for here, not on the Assistant page, so a prompt spoken from any page is not lost.
    onAssistantVoicePrompt(receiveVoicePrompt).then(keep);
    return () => {
      disposed = true;
      unsubs.forEach((u) => u());
    };
  }, [setSnapshot, setLastResult, applyCleanupEdit, setLastTranslation, setTranslationSource, receiveVoicePrompt]);

  return (
    <div className="app">
      <TitleBar />
      <Sidebar />
      <main className="main">
        {section === "dashboard" && <Dashboard />}
        {section === "history" && <History />}
        {section === "snippets" && <Snippets />}
        {section === "dictionary" && <Dictionary />}
        {section === "stats" && <Stats />}
        {section === "models" && <ModelManager />}
        {section === "settings" && <Settings />}
        {section === "translation" && <Translation />}
        {section === "vocabulary" && <Vocabulary />}
        {section === "assistant" && <Assistant />}
      </main>
      <Toasts />
    </div>
  );
}
