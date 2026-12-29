// Shared types mirrored between the React UI and the Rust core.
// Keep in sync with src-tauri/src/{session,insert,dictation,models,storage,audio,asr}.

export type SessionState =
  | "idle"
  | "recording"
  | "processing"
  | "inserting"
  | "completed"
  | "cancelled"
  | "failed";

export interface SessionSnapshot {
  state: SessionState;
  /** Input level 0..1 while recording (for the meter/waveform). */
  level: number;
  /** Human-readable detail for failed/cancelled, else null. */
  message: string | null;
  /** Elapsed recording ms, when applicable. */
  elapsedMs: number;
  /** While recording: true once the mic has delivered audio (Bluetooth headsets can take 1-3 s). */
  micReady: boolean;
  /** Session id; increments on every start. */
  generation: number;
}

/** Result of a text-insertion attempt. Never "inserted" when only copied. */
export type InsertOutcome = "inserted" | "copied-only" | "failed";

export interface InsertResult {
  outcome: InsertOutcome;
  /** Adapter that produced the outcome: "typed" | "clipboard-paste" | "clipboard-copy" | "none". */
  method: string;
  message: string | null;
}

export interface DictationMetrics {
  startLatencyMs: number;
  /** Recording start → first samples from the device; speech before this is lost. */
  firstAudioMs: number | null;
  /** The mic was still open from the previous dictation ("keep microphone ready"). */
  micWasReady: boolean;
  audioMs: number;
  modelLoadMs: number;
  transcribeMs: number;
  stopToTranscriptMs: number;
  stopToInsertMs: number;
  realTimeFactor: number;
  gpu: boolean;
}

export interface DictationResult {
  historyId: string | null;
  /** Recognizer output exactly as produced (never AI-edited). */
  transcript: string;
  /** Cleaned/edited version when post-processing or AI cleanup modified it. */
  editedText?: string | null;
  language: string | null;
  insert: InsertResult;
  metrics: DictationMetrics;
}

export type DataLocality = "local" | "network";

export interface ModelInfo {
  id: string;
  name: string;
  purpose: "speech" | "cleanup" | "vocabulary" | "translation";
  locality: DataLocality;
  sizeBytes: number;
  memoryMb: number;
  languages: string[];
  license: string;
  source: string;
  sha256: string;
  installed: boolean;
  path: string | null;
  selected: boolean;
  integrityVerified: boolean;
  /** Measured speed on this machine (real-time factor), null until benchmarked. */
  measuredRtf: number | null;
  measuredBackend: string | null;
  /** A file the user put in the model folder: no pinned checksum, format-checked only. */
  userAdded: boolean;
}

export interface AsrCapabilities {
  gpuCompiled: boolean;
  /** GPU API in this build ("Vulkan"), null for CPU-only builds. */
  gpuBackend: string | null;
  /** The GPU whisper.cpp would use on this machine now; null when none is usable. */
  gpuDevice: string | null;
  gpuActive: boolean;
  streaming: boolean;
  multilingual: boolean;
}

export interface GpuDevice {
  name: string;
  integrated: boolean;
  memoryMb: number;
}

export interface HardwareProfile {
  gpus: string[];
  cpu: string;
}

export interface HardwareChange {
  before: HardwareProfile;
  after: HardwareProfile;
  detectedAt: string;
}

export interface HardwareStatus {
  gpuCompiled: boolean;
  gpuBackend: string | null;
  /** Usable GPUs in the order whisper.cpp picks from (it uses the first). */
  gpus: GpuDevice[];
  cpu: string;
  /** Hardware changed since an earlier run; cleared by dismissing or running the benchmark. */
  change: HardwareChange | null;
}

export interface AutostartStatus {
  /** False where starting at sign-in is not implemented yet. */
  supported: boolean;
  enabled: boolean;
  /** Turned off in Task Manager / Settings > Apps > Startup. */
  disabledBySystem: boolean;
  /** The startup entry launches a different copy of Voxelle. */
  otherCopy: string | null;
}

export interface InputDevice {
  id: string;
  name: string;
  isDefault: boolean;
}

export interface DashboardSummary {
  dictations: number;
  words: number;
  audioMs: number;
  recent: HistoryEntry[];
}

export interface HistoryEntry {
  id: string;
  createdAt: string; // ISO8601
  /** Raw recognizer output — never overwritten by AI edits. */
  rawTranscript: string;
  /** User- or AI-edited version, stored separately from the raw transcript. */
  editedText: string | null;
  durationMs: number;
  language: string | null;
}

export interface Settings {
  language: string; // "auto" or a whisper language code
  punctuation: boolean;
  autoCapitalize: boolean;
  removeFillerWords: boolean; // cleanup off by default
  storeTranscripts: boolean; // false disables history storage entirely
  saveTranslationsInHistory: boolean; // false keeps voice translations out of History/Word Coach
  saveAiEditsInHistory: boolean; // false keeps Clean up/Pro/Concise rewrites out of History
  retentionDays: number | null; // null = keep forever
  preferGpu: boolean;
  inputDeviceId: string | null; // null = system default microphone
  keepMicReadySecs: number; // 0 = release mic after each dictation; 4294967295 = until quit
  closeToTray: boolean; // closing the window keeps Voxelle running in the tray
  modelDir: string | null;
  selectedSpeechModelId: string | null;
  toggleHotkey: string | null;
  pushToTalkHotkey: string | null;
  cancelHotkey: string | null;
  offlineMode: boolean; // true = block all optional network

  aiCleanupMode: "off" | "light" | "full";
  llmProviderKind: "ollama" | "openai-compat";
  llmEndpoint: string;
  llmModel: string;
  cleanupPrompt: string;

  translateHotkey: string | null;
  translateSourceLang: string;
  translateTargetLang: string;
  translateEngine: "auto" | "whisper-to-english" | "local-llm";

  vocabPaused: boolean;
  vocabRegister: "any" | "everyday" | "academic" | "literary" | "technical" | "historical" | "advanced";

  assistantHotkey: string | null;
  approvedFolders: string[];

  mcpHttpEnabled: boolean;
  mcpHttpPort: number;
  mcpAllowWrites: boolean;
}

export interface DownloadProgress {
  id: string;
  downloadedBytes: number;
  totalBytes: number | null;
}

export interface BenchmarkEntry {
  id: string;
  name: string;
  rtf: number;
  backend: string;
  elapsedMs: number;
}

export interface BenchmarkReport {
  results: BenchmarkEntry[];
  recommendedId: string | null;
}

export interface LlmHealth {
  reachable: boolean;
  isLocal: boolean;
  models: string[];
  error: string | null;
}

export interface CleanupResult {
  text: string;
  latencyMs: number;
  isLocal: boolean;
}

export interface AsyncCleanupEvent {
  historyId: string;
  editedText: string;
  latencyMs: number;
  isLocal: boolean;
}

export interface TranslationOutput {
  sourceText: string;
  translatedText: string;
  sourceLanguage: string;
  targetLanguage: string;
  engineUsed: string;
  latencyMs: number;
  isLocal: boolean;
}

export interface CountItem {
  term: string;
  count: number;
}

export interface SpeechCoachReport {
  transcriptsAnalyzed: number;
  totalWords: number;
  uniqueWords: number;
  typeTokenRatio: number;
  diversityFormula: string;
  sentenceCount: number;
  avgSentenceWords: number;
  minSentenceWords: number;
  maxSentenceWords: number;
  topWords: CountItem[];
  fillers: CountItem[];
  vagueWords: CountItem[];
  repeatedPhrases: CountItem[];
}

export interface VocabWord {
  word: string;
  lemma: string;
  pos: string;
  definition: string;
  register: string;
  example: string;
  originalPhrase: string;
  reason: string;
  differences: string;
  aiExample: boolean;
  status: "suggested" | "saved" | "known" | "learned" | "practiced" | "dismissed";
  practiceCount: number;
  updatedAt: string;
}

export interface DictionaryFile {
  fileName: string;
  entryCount: number;
  error?: string | null;
}

export interface StorageInfo {
  /** false = database could not be opened; nothing is written to disk this session. */
  persistent: boolean;
  dataDir: string;
  modelDir: string;
}

/** Which shortcut is being recorded (src-tauri/src/hotkeys/mod.rs `Role`). */
export type ShortcutRole = "toggle" | "pushToTalk" | "cancel" | "translate" | "assistant";

/** Shortcut recorder updates (src-tauri/src/hotkeys/capture.rs `CaptureUpdate`). */
export type ShortcutCaptureUpdate =
  | { kind: "progress"; keys: string }
  | { kind: "done"; shortcut: string }
  | { kind: "rejected"; reason: string }
  /** No key for a while: listening stopped quietly; nothing changed. */
  | { kind: "ended" }
  /** Esc on its own: the user backed out. */
  | { kind: "dismissed" };

export interface ApprovalRequest {
  token: string;
  toolName: string;
  args: Record<string, unknown>;
  argsHash: string;
  renderedArgs: string;
  risk: "read" | "write" | "destructive" | "external";
}

export interface ToolTraceEntry {
  tool: string;
  decision: string;
  summary: string;
}

export interface AssistantReply {
  answer: string;
  trace: ToolTraceEntry[];
  pendingApproval: ApprovalRequest | null;
  isLocal: boolean;
}

export interface AuditRecord {
  createdAt: string;
  toolName: string;
  argsSha256: string;
  decision: string;
  reason: string;
}

export interface McpStatus {
  running: boolean;
  port: number;
  endpoint: string;
  token: string;
  allowWrites: boolean;
}

export interface Snippet {
  id: string;
  trigger: string;
  expansion: string;
  enabled: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface DictionaryEntry {
  id: string;
  spoken: string;
  term: string;
  enabled: boolean;
  createdAt: string;
  updatedAt: string;
}
