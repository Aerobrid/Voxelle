import { create } from "zustand";
import type { DictationResult, SessionSnapshot, TranslationOutput } from "../ipc/types";
import { core, isTauri } from "../ipc/bridge";

export type SectionId =
  | "dashboard"
  | "history"
  | "snippets"
  | "dictionary"
  | "stats"
  | "translation"
  | "vocabulary"
  | "assistant"
  | "models"
  | "settings";

export interface NavItem {
  id: SectionId;
  label: string;
  /** P0 sections are live; others are visible but labeled planned (never faked). */
  planned: boolean;
}

export const NAV_ITEMS: NavItem[] = [
  { id: "dashboard", label: "Home", planned: false },
  { id: "history", label: "History", planned: false },
  { id: "snippets", label: "Snippets", planned: false },
  { id: "dictionary", label: "Dictionary", planned: false },
  { id: "translation", label: "Translation", planned: false },
  { id: "vocabulary", label: "Word Coach", planned: false },
  { id: "stats", label: "Stats", planned: false },
  { id: "models", label: "Models", planned: false },
  { id: "settings", label: "Settings", planned: false },
  { id: "assistant", label: "Assistant & MCP", planned: false },
];

const IDLE: SessionSnapshot = { state: "idle", level: 0, message: null, elapsedMs: 0, micReady: false, generation: 0 };

/** Dictation timings are kept in memory for the Stats page; this many, newest first. */
export const RECENT_RESULTS_MAX = 25;

export type ToastTone = "ok" | "info" | "error";

export interface Toast {
  id: number;
  text: string;
  tone: ToastTone;
}

interface AppState {
  section: SectionId;
  coreConnected: boolean;
  snapshot: SessionSnapshot;
  /** Most recent finished dictation (shown on the dashboard for correction). */
  lastResult: DictationResult | null;
  /** This session's dictations, newest first (timings are not stored on disk). */
  recentResults: DictationResult[];
  cleanupBusy: boolean;
  translationSource: string;
  lastTranslation: TranslationOutput | null;
  translationBusy: boolean;
  /** A spoken assistant prompt waiting for the Assistant page to run it (it may not be open yet). */
  pendingVoicePrompt: { id: number; text: string } | null;
  receiveVoicePrompt: (text: string) => void;
  takeVoicePrompt: () => string | null;
  toasts: Toast[];
  setLastResult: (r: DictationResult) => void;
  applyCleanupEdit: (historyId: string | null, editedText: string | null) => void;
  runAiRewrite: (historyId: string | null, transcript: string, action: string) => void;
  setTranslationSource: (text: string) => void;
  setLastTranslation: (t: TranslationOutput | null) => void;
  runTextTranslate: (text: string, sourceLang: string, targetLang: string) => void;
  setSection: (s: SectionId) => void;
  setSnapshot: (s: SessionSnapshot) => void;
  pushToast: (text: string, tone?: ToastTone) => void;
  dismissToast: (id: number) => void;
}

let nextToastId = 1;
let nextVoicePromptId = 1;
let toastTimer: ReturnType<typeof setTimeout> | null = null;
const TOAST_MS = 2600;

export const useAppStore = create<AppState>((set, get) => ({
  section: "dashboard",
  coreConnected: isTauri(),
  snapshot: IDLE,
  lastResult: null,
  recentResults: [],
  cleanupBusy: false,
  translationSource: "",
  lastTranslation: null,
  translationBusy: false,
  pendingVoicePrompt: null,
  receiveVoicePrompt: (text) =>
    set({ pendingVoicePrompt: { id: nextVoicePromptId++, text }, section: "assistant" }),
  takeVoicePrompt: () => {
    const pending = get().pendingVoicePrompt;
    if (pending) set({ pendingVoicePrompt: null });
    return pending?.text ?? null;
  },
  toasts: [],
  setLastResult: (lastResult) =>
    set((s) => ({ lastResult, recentResults: [lastResult, ...s.recentResults].slice(0, RECENT_RESULTS_MAX) })),
  applyCleanupEdit: (historyId, editedText) =>
    set((s) => {
      if (!s.lastResult) return s;
      if (historyId != null && s.lastResult.historyId !== historyId) return s;
      return { lastResult: { ...s.lastResult, editedText } };
    }),
  runAiRewrite: (historyId, transcript, action) => {
    if (get().cleanupBusy) return;
    set({ cleanupBusy: true });
    core.runCleanup(historyId, transcript, action).then(
      (res) => {
        set({ cleanupBusy: false });
        get().applyCleanupEdit(historyId, res.text);
        get().pushToast(`Rewritten (${res.latencyMs} ms)`);
      },
      (e) => {
        set({ cleanupBusy: false });
        const msg = e instanceof Error ? e.message : String(e);
        if (!msg.toLowerCase().includes("cancelled")) get().pushToast(msg, "error");
      },
    );
  },
  setTranslationSource: (translationSource) => set({ translationSource }),
  setLastTranslation: (lastTranslation) => set({ lastTranslation }),
  runTextTranslate: (text, sourceLang, targetLang) => {
    if (!text.trim() || get().translationBusy) return;
    set({ translationBusy: true });
    core.translateText(text, sourceLang, targetLang).then(
      (res) => {
        set({ translationBusy: false, lastTranslation: res });
      },
      (e) => {
        set({ translationBusy: false });
        const msg = e instanceof Error ? e.message : String(e);
        if (!msg.toLowerCase().includes("cancelled")) get().pushToast(msg, "error");
      },
    );
  },
  setSection: (section) => set({ section }),
  setSnapshot: (snapshot) => set({ snapshot }),
  pushToast: (text, tone = "ok") => {
    const id = nextToastId++;
    if (toastTimer !== null) clearTimeout(toastTimer);
    // One message at a time reads better than a stack; the newest replaces the rest.
    set({ toasts: [{ id, text, tone }] });
    toastTimer = setTimeout(() => {
      toastTimer = null;
      get().dismissToast(id);
    }, tone === "error" ? TOAST_MS * 2 : TOAST_MS);
  },
  dismissToast: (id) =>
    set((s) => {
      if (toastTimer !== null && s.toasts.some((t) => t.id === id)) {
        clearTimeout(toastTimer);
        toastTimer = null;
      }
      return { toasts: s.toasts.filter((t) => t.id !== id) };
    }),
}));

/** Show a short confirmation ("Copied") from anywhere. */
export const toast = (text: string, tone?: ToastTone) => useAppStore.getState().pushToast(text, tone);
