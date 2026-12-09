import { describe, expect, it } from "vitest";
import type { AutostartStatus, HardwareChange, HardwareStatus, HistoryEntry, SessionSnapshot } from "../ipc/types";
import { autostartHint, cpuAdvice, dayLabel, gpuHint, hardwareChangeText, fmtMs, groupByDay, matchesQuery, median, speedText, stateLabel, todayStats, wordCount, wordsPerMinute } from "./derive";

const entry = (id: string, createdAt: string, raw: string, edited: string | null = null): HistoryEntry => ({
  id,
  createdAt,
  rawTranscript: raw,
  editedText: edited,
  durationMs: 2000,
  language: "en",
});

const snap = (state: SessionSnapshot["state"], micReady = true): SessionSnapshot => ({
  state,
  level: 0,
  message: null,
  elapsedMs: 0,
  micReady,
  generation: 1,
});

describe("stateLabel", () => {
  it("never claims to listen before the mic delivers audio", () => {
    expect(stateLabel(snap("recording", false), true).text).toBe("Starting mic…");
    expect(stateLabel(snap("recording", true), true).text).toBe("Listening");
  });
  it("says so when the core is not connected", () => {
    expect(stateLabel(snap("idle"), false).text).toMatch(/not connected/);
    expect(stateLabel(snap("idle"), true).text).toBe("Ready");
  });
});

describe("todayStats", () => {
  const now = new Date(2026, 9, 15, 15, 0);
  it("counts only today's entries and prefers the edited text", () => {
    const entries = [
      entry("a", new Date(2026, 9, 15, 9, 0).toISOString(), "one two three"),
      entry("b", new Date(2026, 9, 15, 10, 0).toISOString(), "uh hello", "hello world again"),
      entry("c", new Date(2026, 9, 14, 23, 0).toISOString(), "yesterday words here"),
    ];
    expect(todayStats(entries, now)).toEqual({ dictations: 2, words: 6, audioMs: 4000 });
  });
  it("is zero with no history", () => {
    expect(todayStats([], now)).toEqual({ dictations: 0, words: 0, audioMs: 0 });
  });
});

describe("history grouping", () => {
  const now = new Date(2026, 9, 15, 15, 0);
  it("labels today and yesterday, keeps order", () => {
    const entries = [
      entry("a", new Date(2026, 9, 15, 9, 0).toISOString(), "x"),
      entry("b", new Date(2026, 9, 15, 8, 0).toISOString(), "y"),
      entry("c", new Date(2026, 9, 14, 8, 0).toISOString(), "z"),
      entry("d", new Date(2026, 9, 10, 8, 0).toISOString(), "w"),
    ];
    const g = groupByDay(entries, now);
    expect(g.map((x) => x.label).slice(0, 2)).toEqual(["Today", "Yesterday"]);
    expect(g[0].entries.map((e) => e.id)).toEqual(["a", "b"]);
    expect(g).toHaveLength(3);
    expect(dayLabel(new Date(2026, 9, 10), now)).not.toMatch(/Today|Yesterday/);
  });
  it("searches raw and edited text", () => {
    const e = entry("a", now.toISOString(), "Ship the smaller model", "Ship the small model");
    expect(matchesQuery(e, "SMALLER")).toBe(true);
    expect(matchesQuery(e, "small model")).toBe(true);
    expect(matchesQuery(e, "latency")).toBe(false);
    expect(matchesQuery(e, "  ")).toBe(true);
  });
  it("counts words", () => {
    expect(wordCount("  hello   there ")).toBe(2);
    expect(wordCount("")).toBe(0);
  });
});

describe("timing helpers", () => {
  it("formats durations", () => {
    expect(fmtMs(16)).toBe("16 ms");
    expect(fmtMs(1550)).toBe("1.55 s");
  });
  it("reports pace only with enough audio", () => {
    expect(wordsPerMinute(20, 5_000)).toBeNull();
    expect(wordsPerMinute(150, 60_000)).toBe(150);
  });
  it("describes speed both ways", () => {
    expect(speedText(0.2)).toBe("5.0× faster than real time");
    expect(speedText(8.3)).toBe("8.3× slower than real time");
    expect(speedText(0)).toBe("—");
  });
  it("takes medians", () => {
    expect(median([])).toBeNull();
    expect(median([3, 1, 2])).toBe(2);
    expect(median([4, 1, 2, 3])).toBe(2.5);
  });
});

describe("cpuAdvice", () => {
  const base = { modelName: "Whisper Large v3 Turbo (Q5_0)", memoryMb: 1200, measuredCpuRtf: 8.15, gpuActive: false, gpuCompiled: true, gpuDetected: true, preferGpu: false };
  it("explains a heavy model on the CPU with the measured cost and a fix", () => {
    const a = cpuAdvice(base)!;
    expect(a).toContain("about 8.2× as long");
    expect(a).toContain("Enable Use GPU");
  });
  it("stays quiet on the GPU or with a small model", () => {
    expect(cpuAdvice({ ...base, gpuActive: true })).toBeNull();
    expect(cpuAdvice({ ...base, memoryMb: 500 })).toBeNull();
  });
  it("does not suggest the GPU switch when it is already on or unavailable", () => {
    expect(cpuAdvice({ ...base, preferGpu: true })).toContain("could not be initialized");
    expect(cpuAdvice({ ...base, gpuCompiled: false })).toContain("CPU-only");
  });
  it("says there is no GPU instead of blaming initialization or the switch", () => {
    const a = cpuAdvice({ ...base, gpuDetected: false, preferGpu: true })!;
    expect(a).toContain("No compatible GPU");
    expect(cpuAdvice({ ...base, gpuDetected: false })).not.toContain("Enable Use GPU");
  });
});

describe("hardware text", () => {
  const hw = (gpus: string[], gpuCompiled = true): HardwareStatus => ({
    gpuCompiled,
    gpuBackend: gpuCompiled ? "Vulkan" : null,
    gpus: gpus.map((name) => ({ name, integrated: false, memoryMb: 8192 })),
    cpu: "Test CPU",
    change: null,
  });
  it("names the GPU in use, or explains the CPU fallback", () => {
    expect(gpuHint(hw(["NVIDIA GeForce GTX 1080"]), true)).toContain("Using NVIDIA GeForce GTX 1080");
    expect(gpuHint(hw(["NVIDIA GeForce GTX 1080"]), false)).toContain("Available");
    expect(gpuHint(hw([]), true)).toContain("No compatible GPU");
    expect(gpuHint(hw([], false), true)).toContain("CPU only");
  });
  const change = (was: string[], now: string[], cpu = "Test CPU"): HardwareChange => ({
    before: { gpus: was, cpu: "Test CPU" },
    after: { gpus: now, cpu },
    detectedAt: "2026-12-08T00:00:00Z",
  });
  it("describes GPU added, removed, swapped, and CPU changes", () => {
    expect(hardwareChangeText(change([], ["AMD Radeon RX 7800 XT"]))).toMatch(/now available \(AMD Radeon RX 7800 XT\)/);
    expect(hardwareChangeText(change(["NVIDIA GeForce GTX 1080"], []))).toMatch(/is gone.*CPU/);
    expect(hardwareChangeText(change(["NVIDIA GeForce GTX 1080"], ["Intel Arc A770"]))).toMatch(/from NVIDIA GeForce GTX 1080 to Intel Arc A770/);
    expect(hardwareChangeText(change(["X"], ["X"], "New CPU"))).toMatch(/processor changed to New CPU/);
    expect(hardwareChangeText(change([], ["X"]))).toMatch(/run the benchmark/);
  });
  it("explains startup states", () => {
    const a = (p: Partial<AutostartStatus>): AutostartStatus => ({ supported: true, enabled: false, disabledBySystem: false, otherCopy: null, ...p });
    expect(autostartHint(a({ supported: false }))).toMatch(/Not available/);
    expect(autostartHint(a({ disabledBySystem: true }))).toMatch(/Task Manager/);
    expect(autostartHint(a({ enabled: true, otherCopy: "D:\\old\\voxelle.exe" }))).toMatch(/another copy: D:\\old\\voxelle\.exe/);
    expect(autostartHint(a({ enabled: true }))).toMatch(/tray/);
  });
});
