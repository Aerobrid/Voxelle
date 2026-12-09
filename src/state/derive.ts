// Pure view helpers (unit-tested): human state labels, today's stats from real history, day groups.
import type { AutostartStatus, HardwareChange, HardwareStatus, HistoryEntry, SessionSnapshot } from "../ipc/types";

export function stateLabel(s: SessionSnapshot, coreConnected: boolean): { text: string; dot: string } {
  if (!coreConnected) return { text: "Preview — core not connected", dot: "" };
  switch (s.state) {
    case "recording":
      return s.micReady ? { text: "Listening", dot: "dot--recording" } : { text: "Starting mic…", dot: "dot--warming" };
    case "processing":
      return { text: "Transcribing", dot: "dot--processing" };
    case "inserting":
      return { text: "Inserting", dot: "dot--processing" };
    case "failed":
      return { text: "Something went wrong", dot: "dot--failed" };
    default:
      return { text: "Ready", dot: "dot--ready" };
  }
}

export function wordCount(text: string): number {
  return text.trim() === "" ? 0 : text.trim().split(/\s+/).length;
}

function sameLocalDay(a: Date, b: Date): boolean {
  return a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
}

export interface TodayStats {
  dictations: number;
  words: number;
  /** Total recorded audio today, ms. */
  audioMs: number;
}

/** Counts today's dictations from local history (the text the user kept, edited or raw). */
export function todayStats(entries: HistoryEntry[], now: Date = new Date()): TodayStats {
  const today = entries.filter((e) => sameLocalDay(new Date(e.createdAt), now));
  return {
    dictations: today.length,
    words: today.reduce((n, e) => n + wordCount(e.editedText ?? e.rawTranscript), 0),
    audioMs: today.reduce((n, e) => n + e.durationMs, 0),
  };
}

export function dayLabel(d: Date, now: Date = new Date()): string {
  if (sameLocalDay(d, now)) return "Today";
  const y = new Date(now);
  y.setDate(now.getDate() - 1);
  if (sameLocalDay(d, y)) return "Yesterday";
  return d.toLocaleDateString(undefined, {
    weekday: "long",
    month: "long",
    day: "numeric",
    ...(d.getFullYear() !== now.getFullYear() ? { year: "numeric" } : {}),
  });
}

/** Group entries (already newest-first) into consecutive day buckets, preserving order. */
export function groupByDay(entries: HistoryEntry[], now: Date = new Date()): Array<{ label: string; entries: HistoryEntry[] }> {
  const groups: Array<{ label: string; entries: HistoryEntry[] }> = [];
  for (const e of entries) {
    const label = dayLabel(new Date(e.createdAt), now);
    const last = groups[groups.length - 1];
    if (last && last.label === label) last.entries.push(e);
    else groups.push({ label, entries: [e] });
  }
  return groups;
}

/** Case-insensitive match against the kept text and the original transcript. */
export function matchesQuery(e: HistoryEntry, q: string): boolean {
  const needle = q.trim().toLowerCase();
  if (!needle) return true;
  return e.rawTranscript.toLowerCase().includes(needle) || (e.editedText ?? "").toLowerCase().includes(needle);
}

export function fmtMs(ms: number): string {
  return ms >= 1000 ? `${(ms / 1000).toFixed(2)} s` : `${Math.round(ms)} ms`;
}

/** Speaking pace in words per minute, or null with too little audio to mean anything. */
export function wordsPerMinute(words: number, audioMs: number): number | null {
  if (audioMs < 10_000 || words === 0) return null;
  return Math.round(words / (audioMs / 60_000));
}

/** Real-time factor (processing time ÷ audio length) in plain words. */
export function speedText(rtf: number): string {
  if (!(rtf > 0)) return "—";
  return rtf <= 1
    ? `${(1 / rtf).toFixed(1)}× faster than real time`
    : `${rtf.toFixed(1)}× slower than real time`;
}

export function median(values: number[]): number | null {
  if (values.length === 0) return null;
  const v = [...values].sort((a, b) => a - b);
  const mid = Math.floor(v.length / 2);
  return v.length % 2 ? v[mid] : (v[mid - 1] + v[mid]) / 2;
}

/** Catalog models at least this large are slow on a CPU (Medium, Large v3 Turbo). */
const HEAVY_MODEL_MB = 1000;

/**
 * Why dictation is slow and what to do, when a heavy model runs on the CPU; null otherwise.
 * `measuredCpuRtf` is the model's real-time factor measured here on the CPU, if known.
 */
export function cpuAdvice(o: {
  modelName: string;
  memoryMb: number;
  measuredCpuRtf: number | null;
  gpuActive: boolean;
  gpuCompiled: boolean;
  /** A usable GPU was found on this machine. */
  gpuDetected: boolean;
  preferGpu: boolean;
}): string | null {
  if (o.gpuActive || o.memoryMb < HEAVY_MODEL_MB) return null;
  const cost =
    o.measuredCpuRtf != null && o.measuredCpuRtf > 1
      ? `about ${o.measuredCpuRtf.toFixed(1)}× as long as you spoke`
      : "several times as long as you spoke";
  const fix = !o.gpuCompiled
    ? "This build is CPU-only — switch to Small or Base for faster results."
    : !o.gpuDetected
      ? "No compatible GPU was found on this PC — switch to Small or Base for faster results."
      : !o.preferGpu
        ? "Enable Use GPU in Settings, or switch to Small or Base."
        : "GPU acceleration could not be initialized — switch to Small or Base for faster CPU speed.";
  return `${o.modelName} is running on CPU (${cost}). ${fix}`;
}

/** Hint under the Use GPU switch: which device runs transcription, or why it is the CPU. */
export function gpuHint(hw: HardwareStatus, preferGpu: boolean): string {
  if (!hw.gpuCompiled) return "This build runs on the CPU only";
  const gpu = hw.gpus[0];
  if (!gpu) return "No compatible GPU found, so the CPU is used. Voxelle checks again each time it starts.";
  return preferGpu ? `Using ${gpu.name}. Falls back to the CPU automatically.` : `Available: ${gpu.name}`;
}

function gpuList(gpus: string[]): string {
  return gpus.length ? gpus.join(", ") : "no GPU";
}

/** One sentence describing what changed between runs. */
export function hardwareChangeText(c: HardwareChange): string {
  const [was, now] = [c.before.gpus, c.after.gpus];
  const gpuChanged = was.join("\n") !== now.join("\n");
  let what: string;
  if (gpuChanged && was.length === 0) what = `A GPU is now available (${gpuList(now)}). Transcription uses it from now on.`;
  else if (gpuChanged && now.length === 0) what = `The GPU (${gpuList(was)}) is gone, so transcription now runs on the CPU.`;
  else if (gpuChanged) what = `Your GPU changed from ${gpuList(was)} to ${gpuList(now)}.`;
  else what = `Your processor changed to ${c.after.cpu}.`;
  return `${what} Speed measurements were reset; run the benchmark to see which model suits this PC.`;
}

/** Hint under the start-at-sign-in switch, or null when the plain label says it all. */
export function autostartHint(a: AutostartStatus): string {
  if (!a.supported) return "Not available on this platform yet";
  if (a.disabledBySystem) return "Turned off in Task Manager's Startup apps. Turn on here to allow it again.";
  if (a.otherCopy) return `Starts another copy: ${a.otherCopy}. Turn off and on to use this one.`;
  return "Opens quietly in the tray when you sign in, so shortcuts work right away";
}
