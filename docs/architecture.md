# Architecture — Voxelle

Local-first, offline-by-default dictation + voice-AI desktop app. This document is the map. For
function-level detail (every module, IPC command, event, table and lock) see
`developer-guide.md`. Feature maturity and evidence are in `feature-status.md`.

_Last updated: 2026-12-06._

## Stack
- **Shell:** Tauri 2 (Rust host process + WebView2/WebKit renderer). The renderer has **no Node/OS
  access** (context isolation, strict CSP, validated IPC commands only) — security.md §6.
- **Core:** Rust, split into modules with explicit lifecycles (start/health/cancel/stop/cleanup).
- **UI:** React + TypeScript + Vite. Talks to the core only through typed Tauri IPC commands + events.
- **ASR:** whisper.cpp via `whisper-rs`, linked in-process. Behind a `SpeechBackend` trait.
- **Audio:** `cpal` capture on a dedicated thread.
- **Storage:** SQLite (migrations, parameterized queries). Weights live outside the DB.

## Process & thread model
```
┌────────────────────────────────────────────────────────────────┐
│ Tauri core process (Rust)                                        │
│                                                                  │
│  UI (WebView) ──IPC commands──►  Command layer (validated)       │
│       ▲                               │                          │
│       └──────events (state,level)─────┤                          │
│                                       ▼                          │
│   ┌─────────────┐   ┌──────────────┐   ┌────────────────────┐    │
│   │ Hotkey      │   │ Session /    │   │ Storage (SQLite)   │    │
│   │ adapter     │──►│ State machine│──►│ settings/history   │    │
│   └─────────────┘   └──────┬───────┘   └────────────────────┘    │
│                            │                                     │
│        ┌───────────────────┼───────────────────┐                │
│        ▼                   ▼                   ▼                 │
│  ┌───────────┐      ┌──────────────┐    ┌──────────────┐         │
│  │ Audio     │ PCM  │ Speech       │    │ Text         │         │
│  │ capture   │─────►│ backend      │───►│ inserter     │         │
│  │ (cpal/thr)│      │ (whisper/thr)│    │ (adapter)    │         │
│  └───────────┘      └──────────────┘    └──────────────┘         │
│                                                                  │
│  Network module (single egress point) — never used by the        │
│  dictation loop; model downloads + loopback LLM calls only.      │
└────────────────────────────────────────────────────────────────┘
```
Audio capture and inference run **off the UI thread** (dedicated threads/workers) with explicit
cancel and cleanup on stop/error/exit. Every IPC command that can wait on the speech engine, the
disk or the network is `async` and runs on Tauri's blocking pool, so the window never freezes.

Threads: the Tauri main/UI thread; one process-lifetime audio thread (COM MTA on Windows); the
keyboard-hook thread plus a hotkey worker that serializes start/stop requests; a thread per
dictation that transcribes and inserts; the blocking pool for commands; and the optional MCP HTTP
thread with its own single-threaded Tokio runtime.

**Lock order.** `AppState` holds several mutexes. When more than one is needed, take `asr` before
`settings` (model loading reads the model folder from settings while holding `asr`). Code that
holds `settings` must release it before locking `asr`. Copy what you need out of `settings` and
drop the guard first.

## Module boundaries (separable per principles.md)
All Rust paths are under `src-tauri/src/`.
- `src/` (UI) — React app: pages in `sections/`, shared controls in `components/`, IPC in
  `ipc/bridge.ts`. No business logic beyond presentation; pure helpers live in `state/derive.ts`.
- `commands.rs` — every IPC command, validated. `lib.rs` registers them and wires plugins, the tray,
  the overlay window and device notifications.
- `dictation.rs` — the pipeline: start/stop recording, transcribe, deterministic clean-up,
  dictionary, snippets, optional LLM clean-up or translation, insertion, history, events.
- `session/` — the dictation **state machine** (below) and session generations, so a stale result
  from an earlier recording is ignored. Rejects illegal transitions; guarantees mic release.
- `audio/` — `AudioCapture` trait + `cpal` implementation: device enumeration, default-device
  resolution, hotplug notifications, level metering, optional keep-mic-ready, resampling to 16 kHz.
- `asr/` — `SpeechBackend` trait (`load / transcribe / unload / capabilities`) + whisper.cpp
  implementation. CPU always; optional Vulkan GPU with CPU fallback (remembered, so a failing GPU
  is not retried on every dictation). `gpu_devices()` asks ggml which GPUs it can use (once per
  process); with none, models load for the CPU outright and the UI reports the real backend.
- `hardware.rs` — GPU list + CPU name saved in `kv_meta` each start. A change (GPU added, removed
  or swapped, new CPU) clears per-model speed measurements and leaves a notice on Models until the
  user dismisses it or re-runs the benchmark. The "Use GPU" setting is a preference, never reset.
- `autostart.rs` (+ `winreg.rs`) — start at sign-in via the per-user Run key with `--autostart`
  (the window stays hidden; tray only). The registry is the source of truth, including Task
  Manager's `StartupApproved` "off" flag. Windows only; other platforms report unsupported.
- `insert/` — `TextInserter` trait + Windows adapter. Pure `choose_strategy` picks type → paste →
  copy-only from the target (terminal, password field, elevated app, remote desktop, our own
  window). `sanitize_for_insertion` strips control characters and normalizes every line break so
  insertion can never submit a form or run a terminal command. States: inserted / copied-only / failed.
- `hotkeys/` — low-level keyboard hook (Windows), pure chord matcher, shortcut rules, and the
  recorder used by Settings. Self-repairs the hook when Windows drops it.
- `models/` — catalog with pinned sizes and SHA-256, GGML format check, user-supplied models,
  recommendation from measured speed.
- `postprocess.rs` — punctuation, capitalization, filler removal (language-aware), personal
  dictionary replacements, snippet expansion.
- `llm/` — local LLM client (Ollama, OpenAI-compatible). Loopback only, no redirects, token and
  byte caps, total timeout, `<think>` stripping. Used by clean-up, translation and Word Coach.
- `translate/`, `vocab/` — translation and Word Coach.
- `assistant/` + `policy/` — the voice assistant and the deny-by-default policy engine (tool risk
  tiers, single-use approval tokens bound to the exact arguments, approved folders, audit log).
- `mcp/` — MCP server over stdio (`voxelle --mcp`) or loopback HTTP (Host/Origin/Bearer checks,
  size, header and time limits).
- `net/` — the **single** network gate. Every URL is approved by `net::guard_url` (deny-by-default
  host allowlist, HTTPS for remote hosts, loopback for the local LLM). Model downloads are performed
  here; `llm/` sends its own `reqwest` requests after the URL passes the same guard. The dictation
  loop never uses the network unless AI clean-up or LLM translation is turned on (loopback only).
- `storage/` — SQLite schema, migrations, queries; settings struct with defaults.

## Dictation state machine (P0 §0.1)
```
            start (hotkey/UI)                stop                 transcript ready
  idle ───────────────────► recording ──────────────► processing ───────────────► inserting
   ▲                           │  │                       │                           │
   │        cancel             │  │ device error          │ asr error                 │ ok
   ├───────────────────────────┘  └──────────┐            ▼                           ▼
   │                                          ▼         failed ◄───────────────── (insert error)
   │                                       failed                                     │
   │                                          │                                   completed
   └──────────────── (reset) ◄────────────────┴──────────────── (reset) ◄─────── copied-only
```
States: `idle · recording · processing · inserting · completed · cancelled · failed`. Illegal
transitions are rejected. Cancel and error always **release the mic**; a completed dictation
releases it too unless "Keep mic ready" is on, in which case the stream stays open until the idle
timeout. Exactly one
active session at a time (new start requests while non-idle are refused, not queued).

## Security posture (summary; authoritative in 01-security.md)
- Transcripts and all imported/retrieved text are **untrusted data**, never instructions.
- Core ASR/cleanup path: **no tools, no fs, no network** (the local LLM is reached over loopback
  only). Tools exist only in the assistant and MCP features, behind the policy engine.
- Renderer: context isolation + strict CSP + validated IPC; transcripts rendered as text, never HTML.
- Tool file paths are checked lexically against approved folders *before* any filesystem access
  (so UNC/device paths never trigger network or device I/O), then canonicalized and re-checked.
  Tools can never touch the DB, config, model folder or secrets.
- Network egress only through `net/`.

## Data & storage
- SQLite file in the per-user app data dir (Tauri's app data directory; `VOXELLE_DATA_DIR` overrides
  it only for `voxelle --mcp`). Tables: `settings`
  (one JSON row), `history` (immutable `raw_transcript` enforced by a trigger, separate
  `edited_text`), `model_facts` (verification + measured speed), `vocab_words`, `vocab_seen`,
  `policy_audit_log`, `kv_meta` (e.g. the MCP token), `snippets`, `personal_dictionary`.
  Migrations are versioned; a newer schema than the app knows is refused rather than damaged.
- If the database cannot be opened, the app runs on an in-memory database and logs why
  (`storage_info` reports `persistent: false`; the UI does not show this yet).
- History export (JSON to Downloads), per-entry delete, clear all, retention, and a switch that
  turns transcript storage off entirely.
- Model weights live in the model folder (a `model_dir` setting exists but has no UI yet), never in
  the DB, never committed.

## UI ↔ core events
`session_update` (state + mic level), `dictation_result`, `translation_result`,
`assistant_voice_prompt`, `shortcut_capture`, `model_download_progress`, `audio_devices_changed`.
The UI also subscribes to `cleanup_result`, which the core does not currently emit (an unused
listener; see developer-guide.md §12.2). `src/ipc/bridge.ts` has a typed subscribe helper for each.

## Priorities
P0 (dictation) is still *in progress*: its definition of done needs a real-voice run from another
app with networking disabled (`manual-tests.md`). P1–P5 (AI clean-up, translation, Word Coach,
assistant + policy engine, MCP) are built and unit-tested and marked *experimental* in
`feature-status.md`. P6 (performance and future work) is planned.
