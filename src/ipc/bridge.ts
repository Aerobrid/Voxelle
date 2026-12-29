// Typed bridge to the Rust core over Tauri IPC.
// The renderer has no OS/Node access; every capability goes through a validated core command.
// In a plain browser (vite preview / vitest) there is no core: calls reject with CoreNotConnected,
// which the UI renders as an honest "core not connected" state rather than faking data.

import type {
  AsrCapabilities,
  AssistantReply,
  AsyncCleanupEvent,
  AuditRecord,
  AutostartStatus,
  BenchmarkReport,
  CleanupResult,
  DashboardSummary,
  DictationResult,
  DictionaryEntry,
  DictionaryFile,
  DownloadProgress,
  HardwareStatus,
  HistoryEntry,
  InputDevice,
  InsertResult,
  LlmHealth,
  McpStatus,
  ModelInfo,
  SessionSnapshot,
  Settings,
  ShortcutCaptureUpdate,
  ShortcutRole,
  Snippet,
  SpeechCoachReport,
  StorageInfo,
  TranslationOutput,
  VocabWord,
} from "./types";

export class CoreNotConnected extends Error {
  constructor() {
    super("Voxelle core not connected (running outside the desktop app).");
    this.name = "CoreNotConnected";
  }
}

export function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

let coreModulePromise: Promise<typeof import("@tauri-apps/api/core")> | null = null;
let eventModulePromise: Promise<typeof import("@tauri-apps/api/event")> | null = null;

function loadCore() {
  if (!coreModulePromise) coreModulePromise = import("@tauri-apps/api/core");
  return coreModulePromise;
}

function loadEvent() {
  if (!eventModulePromise) eventModulePromise = import("@tauri-apps/api/event");
  return eventModulePromise;
}

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!isTauri()) throw new CoreNotConnected();
  const { invoke } = await loadCore();
  return invoke<T>(cmd, args);
}

/** Subscribe to session snapshots pushed by the core. Returns an unsubscribe fn. */
export async function onSessionUpdate(
  handler: (snap: SessionSnapshot) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await loadEvent();
  return listen<SessionSnapshot>("session_update", (e) => handler(e.payload));
}

/** Subscribe to finished dictations (transcript + insertion outcome + timings). */
export async function onDictationResult(
  handler: (r: DictationResult) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await loadEvent();
  return listen<DictationResult>("dictation_result", (e) => handler(e.payload));
}

/** Updates from the shortcut recorder (see `core.startShortcutCapture`). */
export async function onShortcutCapture(
  handler: (u: ShortcutCaptureUpdate) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await loadEvent();
  return listen<ShortcutCaptureUpdate>("shortcut_capture", (e) => handler(e.payload));
}

/** Fired by the core when OS audio devices connect, disconnect, or change default. */
export async function onAudioDevicesChanged(handler: () => void): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await loadEvent();
  return listen("audio_devices_changed", () => handler());
}

/** Progress updates during consented model download. */
export async function onModelDownloadProgress(
  handler: (p: DownloadProgress) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await loadEvent();
  return listen<DownloadProgress>("model_download_progress", (e) => handler(e.payload));
}

/** Background AI cleanup completion for the latest history entry. */
export async function onCleanupResult(
  handler: (e: AsyncCleanupEvent) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await loadEvent();
  return listen<AsyncCleanupEvent>("cleanup_result", (e) => handler(e.payload));
}

/** Result emitted when a voice translation completes. */
export async function onTranslationResult(
  handler: (e: TranslationOutput) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await loadEvent();
  return listen<TranslationOutput>("translation_result", (e) => handler(e.payload));
}

/** Prompt dictated via assistant voice hotkey. */
export async function onAssistantVoicePrompt(
  handler: (prompt: string) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await loadEvent();
  return listen<{ prompt: string }>("assistant_voice_prompt", (e) => handler(e.payload.prompt));
}

export const core = {
  getSessionSnapshot: () => call<SessionSnapshot>("get_session_snapshot"),
  startDictation: () => call<void>("start_dictation"),
  stopDictation: () => call<DictationResult>("stop_dictation"),
  cancelDictation: () => call<void>("cancel_dictation"),

  getSettings: () => call<Settings>("get_settings"),
  updateSettings: (patch: Partial<Settings>) => call<Settings>("update_settings", { patch }),

  listModels: () => call<ModelInfo[]>("list_models"),
  selectModel: (id: string) => call<void>("select_model", { id }),
  verifyModel: (id: string) => call<boolean>("verify_model", { id }),
  downloadModel: (id: string, consent: boolean) => call<void>("download_model", { id, consent }),
  cancelModelDownload: () => call<void>("cancel_model_download"),
  removeModel: (id: string) => call<void>("remove_model", { id }),
  benchmarkModels: () => call<BenchmarkReport>("benchmark_models"),
  asrCapabilities: () => call<AsrCapabilities>("asr_capabilities"),
  getModelDir: () => call<string>("get_model_dir"),
  openModelFolder: () => call<void>("open_model_folder"),

  getHistory: () => call<HistoryEntry[]>("get_history"),
  getDashboardSummary: (sinceIso: string, recentLimit = 3) =>
    call<DashboardSummary>("get_dashboard_summary", { sinceIso, recentLimit }),
  deleteHistoryEntry: (id: string) => call<void>("delete_history_entry", { id }),
  clearHistory: () => call<number>("clear_history"),
  exportHistory: () => call<string>("export_history"),
  storageInfo: () => call<StorageInfo>("storage_info"),

  listInputDevices: () => call<InputDevice[]>("list_input_devices"),
  copyText: (text: string) => call<void>("copy_text", { text }),
  setHistoryEdit: (id: string, editedText: string | null) =>
    call<HistoryEntry>("set_history_edit", { id, editedText }),

  /** Record the next keys pressed as a shortcut; updates arrive via onShortcutCapture. */
  startShortcutCapture: (role: ShortcutRole) => call<void>("start_shortcut_capture", { role }),
  cancelShortcutCapture: () => call<void>("cancel_shortcut_capture"),

  llmHealth: () => call<LlmHealth>("llm_health"),
  runCleanup: (historyId: string | null, text: string, action: string) =>
    call<CleanupResult>("run_cleanup", { historyId, text, action }),
  cancelLlm: () => call<void>("cancel_llm"),

  startTranslation: () => call<void>("start_translation"),
  translateText: (text: string, sourceLang: string, targetLang: string) =>
    call<TranslationOutput>("translate_text", { text, sourceLang, targetLang }),

  vocabReport: () => call<SpeechCoachReport>("vocab_report"),
  vocabList: (status?: string) => call<VocabWord[]>("vocab_list", { status: status ?? null }),
  vocabDiscover: () => call<VocabWord[]>("vocab_discover"),
  vocabSetStatus: (word: string, status: string) => call<boolean>("vocab_set_status", { word, status }),
  vocabDeleteProfile: () => call<number>("vocab_delete_profile"),
  vocabDictionaries: () => call<DictionaryFile[]>("vocab_dictionaries"),
  openDictionaryFolder: () => call<void>("open_dictionary_folder"),

  startAssistantVoice: () => call<void>("start_assistant_voice"),
  runAssistant: (
    prompt: string,
    selectedContext: string | null,
    approval?: { tool: string; args: Record<string, unknown>; token: string } | null,
  ) =>
    call<AssistantReply>("run_assistant", {
      prompt,
      selectedContext,
      approvedTool: approval?.tool ?? null,
      approvedArgs: approval?.args ?? null,
      approvalToken: approval?.token ?? null,
    }),
  insertAssistantText: (text: string) => call<InsertResult>("insert_assistant_text", { text }),
  validateApprovedPath: (path: string) => call<string>("validate_approved_path", { path }),
  pickApprovedPaths: (folders: boolean) => call<string[]>("pick_approved_paths", { folders }),
  listAuditLog: () => call<AuditRecord[]>("list_audit_log"),

  mcpStatus: () => call<McpStatus>("mcp_status"),
  mcpStartHttp: (port?: number) => call<McpStatus>("mcp_start_http", { port: port ?? null }),
  mcpStopHttp: () => call<McpStatus>("mcp_stop_http"),
  mcpRegenerateToken: () => call<McpStatus>("mcp_regenerate_token"),

  listSnippets: () => call<Snippet[]>("list_snippets"),
  upsertSnippet: (id: string | null, trigger: string, expansion: string, enabled: boolean) =>
    call<Snippet>("upsert_snippet", { id, trigger, expansion, enabled }),
  deleteSnippet: (id: string) => call<boolean>("delete_snippet", { id }),

  listDictionaryEntries: () => call<DictionaryEntry[]>("list_dictionary_entries"),
  upsertDictionaryEntry: (id: string | null, spoken: string, term: string, enabled: boolean) =>
    call<DictionaryEntry>("upsert_dictionary_entry", { id, spoken, term, enabled }),
  deleteDictionaryEntry: (id: string) => call<boolean>("delete_dictionary_entry", { id }),

  getAutostart: () => call<AutostartStatus>("get_autostart"),
  setAutostart: (enabled: boolean) => call<AutostartStatus>("set_autostart", { enabled }),
  hardwareStatus: () => call<HardwareStatus>("hardware_status"),
  dismissHardwareNotice: () => call<void>("dismiss_hardware_notice"),
};
