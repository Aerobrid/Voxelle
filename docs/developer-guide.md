# Voxelle developer guide

This guide describes the Voxelle codebase as it is implemented, for engineers who need to change
it. Every statement was checked against the source at the time of writing. Functions are referred
to by name rather than by line number because the code is under active change; if a statement here
disagrees with the code, the code wins and this guide should be corrected.

Where the behavior could not be confirmed from the code alone, the text says so explicitly.

Contents

1. Overview and repository map
2. Build, run, test
3. Runtime architecture
4. End-to-end dictation flow
5. Module reference (Rust core)
6. IPC reference
7. Data model
8. Frontend architecture
9. Security model as implemented
10. Testing
11. Extending Voxelle
12. Known limitations and platform status

---

## 1. Overview and repository map

Voxelle is a local, offline-first desktop dictation app. It is a Tauri 2 application:

- A Rust core (`src-tauri/`, crate library name `voxelle_core`, binary `voxelle`) owns every
  capability: microphone capture, speech recognition (whisper.cpp through `whisper-rs`), text
  insertion, global hotkeys, storage (SQLite), local LLM calls, the tool policy engine, and an
  MCP server.
- A React + TypeScript renderer (`src/`, built with Vite) draws the UI. It has no direct OS
  access; it calls validated Tauri commands and listens to events.
- Two windows: `main` (the frameless app window) and `overlay` (a small click-through recording
  indicator created by the core at startup).

The main window title and product name are "Voxelle"; the bundle identifier is `com.voxelle.app`.

### 1.1 Top-level directories and files

| Path | Purpose |
|---|---|
| `assets/branding/` | Logo master (`voxelle-logo-master.svg`) and the derived 1024 px app icon (`voxelle-icon-1024.png`). |
| `bench/corpus/` | ASR evaluation corpus: `sentences.tsv` (12 original sentences), `make-corpus.ps1` (renders them to `audio/<id>.wav` with the offline Windows SAPI voice; audio is git-ignored), `README.md`. |
| `dist/` | Vite build output (git-ignored); Tauri's `frontendDist` points here. |
| `docs/` | Project documentation (principles, security, architecture, decisions, feature status, priorities, manual tests, platform notes, MCP setup, dependencies, UI direction, this guide). |
| `node_modules/` | npm dependencies (git-ignored). |
| `scripts/` | Build and measurement helpers (see below). |
| `src/` | React renderer. |
| `src-tauri/` | Rust core and Tauri configuration. |
| `index.html` | Main window HTML entry (with a CSP meta tag); loads `src/main.tsx`. |
| `overlay.html` | Overlay window HTML entry (with a CSP meta tag); loads `src/overlay/main.tsx`. |
| `package.json`, `package-lock.json` | npm manifest and lock file. |
| `vite.config.ts` | Vite and Vitest configuration (two pages: `main`, `overlay`). |
| `tsconfig.json`, `tsconfig.node.json` | TypeScript configuration (strict, `noEmit`, `vitest/globals`). |
| `LICENSE`, `NOTICE` | Apache-2.0 license and third-party notices. |
| `README.md` | Public project readme. |
| `.gitignore` | Generated from `docs/gitignore.txt`. |

### 1.2 `scripts/`

| File | Purpose |
|---|---|
| `scripts/win-env.cmd` | Runs any command inside the native Windows build environment Voxelle needs (see section 2.1). |
| `scripts/bench-asr.ps1` | Runs the `asr_bench` example over a model × backend matrix and appends JSON lines (speed, WER, peak RAM, VRAM delta) to `bench/results/asr-latest.jsonl`. |
| `scripts/insert-probe.ps1` | Measures insertion success with the production Windows inserter (`insert_once` example) against a harness-owned WinForms text box, and checks the user's clipboard text is unchanged. |
| `scripts/make-icon.mjs` | Generates `assets/branding/voxelle-icon-1024.png` (no dependencies; hand-encodes PNG with `node:zlib`). Its output feeds `tauri icon`. |

### 1.3 `src-tauri/`

| File | Purpose |
|---|---|
| `Cargo.toml`, `Cargo.lock` | Crate manifest. Features: `default = []`, `gpu-vulkan = ["whisper-rs/vulkan"]`. Dev-dependency `hound` (WAV I/O for examples/tests). Release profile: `strip`, `lto`, `opt-level = "s"`, `codegen-units = 1`. |
| `build.rs` | Calls `tauri_build::build()`. |
| `tauri.conf.json` | Tauri config: identifier `com.voxelle.app`, dev URL `http://localhost:5173`, `beforeDevCommand = npm run dev`, `beforeBuildCommand = npm run build`, main window 1040×720 (min 840×560, `decorations: false`), CSP. |
| `capabilities/default.json` | Grants `core:default` to windows `main` and `overlay`. |
| `capabilities/main-window.json` | Grants the main window `core:window:allow-start-dragging`, `allow-minimize`, `allow-toggle-maximize`, `allow-is-maximized`, `allow-close` (needed by the custom title bar). |
| `gen/schemas/*.json` | Tauri-generated capability schemas (generated; do not edit by hand). |
| `icons/` | Platform icons derived from the branding source by `tauri icon`. |
| `src/main.rs` | Binary entry: `--mcp` runs the stdio MCP server; otherwise starts the app. |
| `src/lib.rs` | Library root: module declarations, `run()` (Tauri builder, setup, command registration). |
| `src/app_state.rs` | `AppState` (all shared state) and `SessionMode`. |
| `src/commands.rs` | Every Tauri IPC command. |
| `src/dictation.rs` | Dictation controller: start, stop, cancel, toggle, model loading, preload. |
| `src/session/mod.rs` | `Session` wrapper and `SessionSnapshot` (what the UI sees). |
| `src/session/state.rs` | Pure session state machine (`SessionState`, `Event`, `transition`). |
| `src/audio/mod.rs` | `AudioCapture` trait, audio types, level/peak helpers, resampler. |
| `src/audio/cpal_capture.rs` | `CpalCapture`: the cpal-based capture service thread, device selection, `watch_device_changes`, Windows hot-plug watcher. |
| `src/asr/mod.rs` | `SpeechBackend` trait, `CancelToken`, `Capabilities`, segment joining. |
| `src/asr/whisper.rs` | `WhisperBackend` (whisper-rs), GPU/CPU loading, transcription, abort callback. |
| `src/asr/wer.rs` | Word error rate helpers for tests and benchmarks. |
| `src/postprocess.rs` | Deterministic cleanup (fillers, punctuation, capitalization), personal dictionary, snippets. |
| `src/insert/mod.rs` | `TextInserter` trait, insertion outcome types, sanitizer, strategy selection. |
| `src/insert/windows.rs` | `WindowsInserter`: foreground inspection, typing via `SendInput`, clipboard paste/restore, UIA verification. |
| `src/hotkeys/mod.rs` | Shortcut parsing/formatting, rules, `Bindings`, `Matcher`, worker thread, recorder entry points. |
| `src/hotkeys/windows.rs` | Low-level keyboard hook (`WH_KEYBOARD_LL`) thread, rehook timer, layout-hotkey detection, recorder plumbing. |
| `src/hotkeys/capture.rs` | Pure shortcut-recorder state machine (`Capture`, `CaptureUpdate`). |
| `src/models/mod.rs` | Model catalog, user-added model files, integrity verification, recommendation. |
| `src/net/mod.rs` | The network module: URL/egress guards, allowlist, verified download (WinHTTP on Windows). |
| `src/storage/mod.rs` | `Settings` (with defaults) and `HistoryEntry`. |
| `src/storage/db.rs` | `Store` (SQLite): migrations and all queries. |
| `src/llm/mod.rs` | Local LLM provider (Ollama / OpenAI-compatible), cleanup prompts, health check. |
| `src/translate/mod.rs` | Translation via Whisper-to-English or the local LLM. |
| `src/vocab/mod.rs` | Word Coach: speech report, embedded lexicon, word discovery. |
| `src/vocab/builtin_lexicon.tsv.gz` | Embedded English lexicon (WordNet 3.0 derived; about 22k entries). |
| `src/vocab/uncommon-en.txt` | Embedded uncommon-word list used for the `advanced` register. |
| `src/policy/mod.rs` | Tool policy engine, approval tokens, audit logging, approved-path resolution. |
| `src/assistant/mod.rs` | Assistant tool executor and the bounded tool-calling loop; document readers. |
| `src/mcp/mod.rs` | MCP server: stdio and loopback HTTP transports, token handling. |
| `src/overlay.rs` | Creates and shows/hides the overlay window. |
| `src/tray.rs` | Tray icon, tray menu, close-to-tray handling, `show_main`. |
| `examples/asr_bench.rs` | Repeatable ASR benchmark over `bench/corpus`. |
| `examples/capture_repeat.rs` | Repeats start/stop/transcribe/clipboard on one thread; reports mic start latency and Bluetooth wake delay. |
| `examples/insert_once.rs` | Inserts text with the production inserter only if the foreground window title matches `--expect-title` (Windows only). |
| `examples/mic_probe.rs` | Records a few seconds through the app's capture path and optionally transcribes it. |
| `examples/play_to_device.rs` | Plays a WAV to a named output device (for virtual-cable loopback testing). |
| `tests/asr_model.rs` | Integration tests against a real whisper model (gated on `VOXELLE_TEST_MODEL`). |

### 1.4 `src/` (renderer)

| File | Purpose |
|---|---|
| `main.tsx` | Main window entry: bundled fonts, `theme.css`, renders `<App/>` in `React.StrictMode`. |
| `App.tsx` | Shell: title bar, sidebar, active section, toasts; subscribes to core events. |
| `ipc/bridge.ts` | Typed wrappers for every command (`core.*`) and event (`on*`); `CoreNotConnected`, `isTauri`. |
| `ipc/types.ts` | TypeScript mirrors of the Rust serialized types. |
| `ipc/transitions.ts` | UI mirror of the session guards (`canStart`, `canStop`, `canCancel`, `isTerminal`). |
| `ipc/transitions.test.ts` | Tests for the guards. |
| `state/store.ts` | zustand store: section, snapshot, last/recent results, AI rewrite and translation actions, toasts. |
| `state/useCore.ts` | `useCore` hook mapping a core call to `loading`/`ok`/`disconnected`/`error`. |
| `state/derive.ts` | Pure view helpers (state labels, today stats, day grouping, formatting, CPU advice). |
| `state/derive.test.ts` | Tests for the helpers. |
| `components/BrandMark.tsx` | SVG mark derived from the logo. |
| `components/Gate.tsx` | Renders `useCore` loading/disconnected/error states. |
| `components/Icons.tsx` | Inline SVG icon set. |
| `components/Modal.tsx` | Small centered dialog. |
| `components/Select.tsx` | Custom accessible dropdown (`typeAhead` helper is exported). |
| `components/Select.test.ts` | Tests for `typeAhead`. |
| `components/ShortcutRecorder.tsx` | Shortcut field and recorder dialog; `KeyChips`, `spacedKeys`. |
| `components/shortcutUtils.ts` | DOM key code → canonical shortcut string mapping. |
| `components/shortcutUtils.test.ts` | Tests for the mapping. |
| `components/Sidebar.tsx` | Navigation from `NAV_ITEMS`. |
| `components/Switch.tsx` | Checkbox styled as a switch. |
| `components/TitleBar.tsx` | Frameless window chrome (drag region, state label, window buttons). |
| `components/Toasts.tsx` | Toast renderer. |
| `components/VoiceOrb.tsx` | Home screen start/stop button driven by the real mic level. |
| `overlay/main.tsx` | Overlay window entry. |
| `overlay/Overlay.tsx` | Recording indicator pill. |
| `overlay/bars.ts` | Overlay bar animation and label helpers. |
| `overlay/bars.test.ts` | Tests for the overlay helpers. |
| `overlay/overlay.css` | Overlay styles. |
| `sections/Dashboard.tsx` | Home: orb, hints, today stats, last dictation editor, recent entries. |
| `sections/History.tsx` | History list, search, copy, delete, export, clear. |
| `sections/Snippets.tsx` | Snippet CRUD. |
| `sections/Dictionary.tsx` | Personal dictionary CRUD. |
| `sections/Stats.tsx` | In-memory session timings and measured model speeds. |
| `sections/Translation.tsx` | Translation settings, voice translation, text translation. |
| `sections/Vocabulary.tsx` | Word Coach (suggested/saved words, speech report). |
| `sections/Assistant.tsx` | Assistant prompt, approvals, approved paths, MCP server controls, audit log. |
| `sections/ModelManager.tsx` | Model list, download with consent, select, verify, remove, benchmark. |
| `sections/Settings.tsx` | Shortcuts, microphone, transcription, AI cleanup, privacy settings. |
| `sections/Planned.tsx` | Placeholder page for planned sections; currently not referenced by any section. |
| `styles/theme.css` | Design tokens and all main-window styles. |

---

## 2. Build, run, test

Prerequisites: Node.js with npm, a Rust toolchain, and on Windows the Visual Studio C++ build
tools plus LLVM (libclang, used by bindgen in `whisper-rs-sys`). The Vulkan build additionally
needs the LunarG Vulkan SDK.

### 2.1 `scripts\win-env.cmd` and why it exists

whisper.cpp is compiled by CMake through the `cmake` crate. Two problems appear with the default
Visual Studio generator on Windows (recorded in `docs/decisions.md` and in the script header):

1. The `cmake` crate overwrites `CMAKE_<LANG>_FLAGS_RELEASE` and drops `/O2`, so whisper.cpp ends
   up unoptimized (the script comment cites roughly 10× slower on CPU).
2. The Vulkan shader sub-build exceeds `MAX_PATH` under MSBuild, and its resource-compiler step
   fails on paths that contain spaces.

The script works around both. In order, it:

1. Locates Visual Studio with `vswhere` (requires the VC x86/x64 tools component) and calls
   `vcvars64.bat`.
2. Sets `LIBCLANG_PATH` if unset, trying `%ProgramFiles%\LLVM\bin`, the VS-bundled LLVM, and
   `%ProgramFiles(x86)%\LLVM\bin`.
3. Sets `VULKAN_SDK` if unset to the newest folder under `%SystemDrive%\VulkanSDK`, and prepends its
   `Bin` to `PATH`.
4. Sets `CARGO_TARGET_DIR` if unset to `%USERPROFILE%\.voxelle-target`; if that path contains a
   space it falls back to `%PUBLIC%\.voxelle-target`, then `%SystemDrive%\vxt`.
5. Sets `CMAKE_GENERATOR=Ninja`.
6. Runs the rest of the command line (`%*`).

Because `CARGO_TARGET_DIR` is moved out of the repository, build outputs (including example
binaries) are under that directory, not `src-tauri/target`.

### 2.2 Commands

Run from the repository root unless noted. These are the commands that exist in `package.json`,
the scripts, and the script/example headers.

| Goal | Command |
|---|---|
| Install JS dependencies | `npm install` |
| Dev app (CPU) | `scripts\win-env.cmd npm run tauri dev` |
| Dev app (Vulkan) | `scripts\win-env.cmd npm run tauri dev -- --features gpu-vulkan` |
| Release build (from `src-tauri\`) | `..\scripts\win-env.cmd cargo build --release --features gpu-vulkan` |
| Packaged app | `scripts\win-env.cmd npm run tauri build` (add `-- --features gpu-vulkan` for Vulkan) |
| Frontend dev server only | `npm run dev` (Vite on port 5173, `strictPort`) |
| Frontend production build | `npm run build` (`tsc --noEmit && vite build`) |
| Preview built frontend in a browser | `npm run preview` (the UI shows "core not connected") |
| Frontend tests | `npm test` (`vitest run`); `npm run test:watch` for watch mode |
| Rust unit + integration tests (from `src-tauri\`) | `..\scripts\win-env.cmd cargo test` |
| Stdio MCP server | `voxelle --mcp` (add `--mcp-allow-writes` to allow the one write tool) |

The `tauri` npm script is a pass-through to the Tauri CLI. The packaged-app row is a standard Tauri
CLI invocation through that script; the repository does not document a release packaging
procedure beyond this.

### 2.3 GPU features

| Feature | Effect |
|---|---|
| (none) | CPU-only build. `asr::GPU_COMPILED` is false; `Settings::prefer_gpu` defaults to false. |
| `gpu-vulkan` | Enables `whisper-rs/vulkan`. `GPU_COMPILED` is true, `GPU_BACKEND` reports "Vulkan", `prefer_gpu` defaults to true. GPU loads also enable flash attention. |

There is no CUDA feature in `Cargo.toml`; Vulkan was chosen as the only GPU backend (see
`docs/decisions.md`). At runtime `WhisperBackend::load` tries the GPU first when requested and
falls back to CPU, so a Vulkan build still runs on machines without a usable GPU.

### 2.4 Examples

Run from `src-tauri\` through `..\scripts\win-env.cmd`.

| Example | Usage (from its header) | Notes |
|---|---|---|
| `asr_bench` | `cargo run --release --example asr_bench -- --model <file.bin> --corpus ../bench/corpus [--gpu] [--gap <secs>] [--limit <n>]` | Also `--threads <n>` and `--auto-language`. Prints per-clip results and one `RESULT {json}` line (load ms, first-call ms, mean/p50/max ms, RTF, WER). |
| `capture_repeat` | `cargo run --example capture_repeat --features gpu-vulkan -- [--model <file.bin>] [--rounds 4] [--gpu] [--keep <secs>]` | Copies a probe string to the clipboard each round (Windows). With `--keep`, also checks the idle close. |
| `insert_once` | `cargo run --example insert_once -- --expect-title "Voxelle insertion probe" --text "hello"` | Also `--text-file <path>`. Refuses (exit 3) unless the foreground title matches exactly. Windows only. |
| `mic_probe` | `cargo run --release --example mic_probe -- --model <file.bin> [--seconds 3] [--gpu]` | Lists input devices, records, reports levels and stop→text latency. |
| `play_to_device` | `cargo run --example play_to_device -- --device "CABLE Input" --wav ../bench/corpus/audio/s01.wav [--lead-ms 500]` | Picks the first output device whose name contains `--device`. |

`scripts\bench-asr.ps1` expects two separately built `asr_bench` binaries, one CPU and one Vulkan,
in `%USERPROFILE%\.voxelle-cpu` and `%USERPROFILE%\.voxelle-vk` (overridable with
`VOXELLE_CPU_TARGET` and `VOXELLE_VK_TARGET`); its header shows the build commands. Its default
model directory is `%LOCALAPPDATA%\com.voxelle.app\models`.

### 2.5 `VOXELLE_TEST_MODEL`

`src-tauri/tests/asr_model.rs` reads `VOXELLE_TEST_MODEL`, which must point at a whisper.cpp model
file (for example `ggml-base-q5_1.bin`). When it is unset or not a file, the model-dependent tests
return early and pass trivially (one prints a "skipped" note). The corpus clips (`s01`, `s03`) must
also exist; generate them with `bench\corpus\make-corpus.ps1`.

Example (from `src-tauri\`, in cmd):

```bat
set VOXELLE_TEST_MODEL=%LOCALAPPDATA%\com.voxelle.app\models\ggml-base-q5_1.bin
..\scripts\win-env.cmd cargo test --test asr_model
```

### 2.6 Other environment variables

| Variable | Read by | Effect |
|---|---|---|
| `VOXELLE_DATA_DIR` | `mcp::resolve_default_db_path` | Overrides where the stdio MCP server looks for `voxelle.db`. The desktop app itself uses Tauri's app data directory. |
| `VOXELLE_CPU_TARGET`, `VOXELLE_VK_TARGET` | `scripts/bench-asr.ps1` | Locations of the CPU and Vulkan benchmark builds. |
| `LIBCLANG_PATH`, `VULKAN_SDK`, `CARGO_TARGET_DIR` | `scripts/win-env.cmd` | Respected if already set; otherwise filled in. |

---

## 3. Runtime architecture

### 3.1 Process start

`main.rs`:

- `voxelle --mcp [--mcp-allow-writes]` calls `mcp::run_stdio_from_env(allow_writes)` and never
  starts the GUI.
- Any other invocation calls `voxelle_core::run()`.
- Release builds use the Windows GUI subsystem (`windows_subsystem = "windows"`), so they have no
  console.

`lib.rs::run()`, in order:

1. Registers `tauri_plugin_single_instance` first; a second launch calls `tray::show_main` in the
   running instance and exits.
2. In `setup`:
   1. Creates the model directory `app_local_data_dir()/models`.
   2. Builds `AppState::new(model_dir, platform_inserter(), app_data_dir()/voxelle.db)` and
      registers it with `app.manage`.
   3. Calls `select_default_model` (first run only: picks a recommended installed catalog model),
      then `apply_retention`, then `dictation::preload_selected_model`.
   4. Starts `audio::watch_device_changes`, whose callback emits `audio_devices_changed`.
   5. Builds `hotkeys::Bindings::from_settings` (falling back to defaults on error).
   6. Calls `tray::create` and `overlay::create`; failures are logged, not fatal.
   7. Calls `hotkeys::start` and stores the shared bindings in `state.hotkeys`. On failure, global
      shortcuts are unavailable and the app continues.
   8. If `mcp_http_enabled` is set, starts the loopback HTTP MCP server.
3. Registers the 54 commands (section 6) and runs the event loop.

`platform_inserter()` returns `WindowsInserter` on Windows and `UnsupportedInserter` elsewhere.

### 3.2 Threads

| Thread | Created by | Role |
|---|---|---|
| Main (event loop) | Tauri | Window events, tray events, and synchronous (non-`async`) commands. In Tauri 2, a non-async command runs on the main thread, so a slow sync command can stall the UI. |
| Async runtime and blocking pool | Tauri (`tauri::async_runtime`) | `async` commands; `commands::blocking` moves their work onto `spawn_blocking`. |
| `voxelle-audio` | `cpal_capture::service()` (one per process, lazily) | Owns every cpal stream; serves `List`, `Open`, `Idle`, `Busy`, `Close`, `DeviceEvent`, `SetNotify` commands over an mpsc channel. |
| cpal callback thread(s) | cpal | Input data callback: level metering and appending samples (with `try_lock`). |
| Hot-plug notifications (Windows) | `IMMNotificationClient`, registered by the audio service thread after it joins the COM MTA | Device events are forwarded to the audio service, which debounces them (`HOTPLUG_DEBOUNCE`, 180 ms) in its own loop before invalidating stale idle streams and running the change callback. |
| Level monitor | `dictation::spawn_level_monitor` (one per recording) | Every 50 ms: updates level, mic-ready and elapsed time; turns a device disconnect into `DeviceError`. Exits when the generation changes or the state leaves `Recording`. |
| Model preload | `dictation::preload_selected_model` (one per call) | Holds the `asr` lock while loading and warming up the selected model. |
| `voxelle-key-hook` (Windows) | `hotkeys::windows::install` | Installs `WH_KEYBOARD_LL`, runs the message loop at `THREAD_PRIORITY_TIME_CRITICAL`, reinstalls the hook every 30 s and on request. |
| `voxelle-hotkey-worker` | `hotkeys::start` | Executes queued hotkey actions in order by calling the dictation controller. Blocks for the whole stop→insert pipeline. |
| Cancel thread | `hotkeys::start` send closure | Each Cancel hotkey spawns a short thread calling `dictation::cancel`, bypassing the worker queue. |
| Win-key mask | `hotkeys::windows` | Short thread that injects the mask key (VK 0xE8) so a Win-based chord does not open the Start menu. |
| Recorder emitter and idle watch | `hotkeys::begin_capture` | One thread forwards `CaptureUpdate`s as `shortcut_capture` events; another ends the recording after 15 s without key events. |
| Overlay linger | `overlay::sync` | Hides the overlay after a delay on terminal states (generation-guarded). |
| Tray "dictate" | `tray::create` menu handler | Spawns a thread that calls `dictation::toggle`. |
| `voxelle-mcp-http` | `mcp::start_http` | Current-thread tokio runtime serving the loopback HTTP MCP endpoint. |
| LLM request | `llm::HttpLlmProvider::complete` | Builds a current-thread tokio runtime per call on the calling thread. |
| File picker (Windows) | `commands::pick_approved_paths` | Dedicated STA thread for `IFileOpenDialog`. |

### 3.3 `AppState` fields

`AppState` is created once in `setup` and shared through Tauri's managed state.

| Field | Type | Guards / meaning |
|---|---|---|
| `session` | `Mutex<Session>` | The session state machine, generation counter, and volatile UI fields (level, message, elapsed, mic-ready). |
| `session_mode` | `Mutex<SessionMode>` | `Dictation`, `Translate` or `Assistant` for the current session; set in `start_mode`, read in `stop`. |
| `settings` | `Mutex<Settings>` | In-memory copy of persisted settings. Written through to the database on every change. |
| `store` | `Store` | SQLite access. `Store` is cloneable and wraps `Arc<Mutex<Connection>>`, so every query serializes on that inner mutex. |
| `storage_persistent` | `bool` | False when the database could not be opened and an in-memory database is used. |
| `default_model_dir` | `PathBuf` | `app_local_data_dir/models`; `settings.model_dir` overrides it. |
| `model_facts` | `Mutex<HashMap<String, ModelRuntimeFacts>>` | Per-model `integrity_verified`, `measured_rtf`, `measured_backend`. |
| `audio` | `Mutex<Box<dyn AudioCapture>>` | The capture adapter (`CpalCapture`). |
| `asr` | `Mutex<Box<dyn SpeechBackend>>` | The speech backend (`WhisperBackend`). Held for an entire model load, transcription, warm-up or benchmark. |
| `asr_cancel` | `CancelToken` | Cancels transcription (and, in `stop`, the follow-up LLM cleanup/translation) without taking the `asr` lock. |
| `inserter` | `Mutex<Box<dyn TextInserter>>` | Platform text inserter. |
| `id_counter` | `AtomicU64` | Suffix for history ids. |
| `session_active` | `AtomicBool` | True while `Recording` or `Processing`. Lock-free so the keyboard hook can read it (Cancel is only active during a session). |
| `hotkeys` | `Mutex<Option<SharedBindings>>` | Handle to the live bindings (`Arc<RwLock<Bindings>>`) read by the hook. `None` if the hook failed to start. |
| `last_start_latency_ms` | `AtomicU64` | Mic start latency of the current recording, for metrics. |
| `last_mic_was_ready` | `AtomicBool` | Whether the mic was already open at start ("keep mic ready"). |
| `download_cancel` | `AtomicBool` | Cancels the model download. |
| `download_active` | `AtomicBool` | Allows only one download at a time. |
| `llm_cancel` | `CancelToken` | Cancels UI-initiated LLM work (`run_cleanup`, `translate_text`, `vocab_discover`, `run_assistant`). |
| `policy` | `Arc<PolicyEngine>` | Tool policy engine, shared with the HTTP MCP server. |
| `forbidden_roots` | `Vec<PathBuf>` | The default model directory and the database's parent directory; never readable by tools. |
| `mcp_http` | `Mutex<Option<McpHttpHandle>>` | Running HTTP MCP server, if any. |

`AppState::new`:

1. Opens the database, or falls back to an in-memory store.
2. Loads settings, then runs `hotkeys::canonicalize` and `hotkeys::repair`; repaired shortcuts are
   saved and logged.
3. Rebuilds model facts. A stored `integrity_verified` survives only if the stored file stamp
   (size and mtime) equals the current file's stamp.
4. Computes `forbidden_roots`.
5. Creates `CpalCapture` with `set_keep_open` from `Settings::keep_mic_ready()`.

Helper methods:

| Method | Behavior |
|---|---|
| `model_dir()` | Locks `settings` briefly. |
| `facts(id)` | Locks `model_facts` briefly. |
| `update_facts(id, f)` | Locks `model_facts`, releases it, then calls `model_dir()` (locks `settings`) to stamp verified files, then writes through `store`. |
| `save_settings(s)` | Database write only. |
| `apply_retention()` | Locks `settings` briefly; purges history older than `retention_days` (0 is treated as "keep forever"). |

### 3.4 Lock ordering

There is no central lock-order declaration. The rules below are inferred from the call sites and
from the comment on `commands::remove_model`, which states the intended order ("`asr` before
`settings`").

Orders that occur (A → B means B is acquired while A is held):

| Order | Where |
|---|---|
| `session` → `session_mode` | `dictation::start_mode` |
| `session` → `audio` | `start_mode` (mic open happens with the session lock held), `cancel`, the level monitor |
| `asr` → `settings` (via `model_dir`) | `ensure_model_loaded`, `update_facts`, and therefore `stop`, `preload_selected_model`, `benchmark_models` |
| `asr` → `model_facts` → (released) → `settings` → store connection | `update_facts` called while `asr` is held |
| `settings` → store connection | `update_settings`, `select_model`, `remove_model`, `select_default_model` (save while holding settings) |
| `settings` → `hotkeys` → bindings `RwLock` (write) | `update_settings` |
| `mcp_http` → store connection | `build_mcp_status` (`get_or_create_token` with `mcp_http` still held) |

Rules to follow when changing code:

1. Never acquire `asr` while holding `settings`. Model loading takes `settings` under `asr`, so the
   reverse order can deadlock. Copy what you need out of `settings` and drop the guard first
   (`remove_model` does this).
2. Never hold `asr` while waiting on `session`. `stop` takes `session` only in short scopes before
   and after the `asr` scope.
3. Keep `session` scopes short. `emit` (which calls `overlay::sync` and emits `session_update`) is
   called with `session` held. That is existing practice, but nothing that can block for long
   belongs there. The exception is `start_mode`, which deliberately holds `session` across opening
   the microphone so that a racing stop or toggle sees a consistent state.
4. Cancellation never takes `asr`. `dictation::cancel` uses `asr_cancel` and the `session` and
   `audio` locks only, so it stays responsive during a transcription.
5. The keyboard hook procedure must not block. It reads `session_active` atomically and uses
   `try_read` on the bindings and `try_lock` on the matcher, passing the key through on
   contention. While the recorder is active it does take the `CAPTURE` and `DRAIN` statics with
   blocking locks; those are held only briefly by other code.
6. Do not call `.lock()` twice on the same `Mutex` in one expression. Rust `std::sync::Mutex` is
   not reentrant.

---

## 4. End-to-end dictation flow

This traces a hands-free dictation started by the global shortcut, with the default settings and
a model installed. Push-to-talk, the Home screen orb, and the tray menu enter at different points
but share the same controller functions.

### 4.1 Key press to recording

1. `hotkeys::windows::hook_proc` receives the key on the `voxelle-key-hook` thread. It ignores
   injected events (`LLKHF_INJECTED`). It reads the bindings with `try_read`, locks the matcher
   with `try_lock`, and calls `Matcher::on_key(bindings, code, down, session_active)`.
2. The `Outcome` lists actions (`Toggle` here), whether to swallow the key, and whether to mask the
   Win key. Actions go to the `send` closure created in `hotkeys::start`. `Cancel` is handled on
   its own thread; every other action is queued with its timestamp.
3. `hotkeys::run_worker` on `voxelle-hotkey-worker` receives the action. A start-type action
   (`Toggle`, `Translate`, `Assistant`, `PttPressed`) that was queued before the previous action
   finished is dropped unless a recording is in progress. Then it calls `dictation::toggle`.
4. `dictation::toggle_mode` reads the state. From `Idle` or a terminal state it calls
   `start_mode(app, Dictation)`.
5. `dictation::start_mode`:
   1. Reads `input_device_id`.
   2. Locks `session` and applies `Event::Start`; the generation is incremented.
   3. Sets `session_mode` and resets `asr_cancel`.
   4. Calls `audio.start(device)`. `CpalCapture` either reuses an idle open stream (keep mic
      ready) or asks the audio service to open the device. On failure it aborts the capture,
      applies `DeviceError`, sets the message, emits, and returns the error.
   5. Emits `session_update` (state `recording`) and records the start latency and whether the
      mic was already open.
   6. Spawns the level monitor.
6. `emit` sets `session_active`, calls `overlay::sync` (shows the overlay), and emits
   `session_update`. The main window store (`setSnapshot`) and the overlay window both listen to
   it.

### 4.2 Recording

The cpal callback appends samples once recording starts, records the time of the first real
samples (`first_audio_ms`), and stores a level computed by `audio::level_from_samples` (−60 to
0 dBFS mapped to 0..1). The level monitor copies level, mic-ready and elapsed time into the session
every 50 ms and emits. If the device reports `DeviceNotAvailable` or `StreamInvalidated`, the
monitor aborts the capture, applies `DeviceError` with a message, and stops. Recording is capped
at `MAX_RECORDING_SECS` (900 s) in the capture service.

### 4.3 Stop to insertion (`dictation::stop`)

1. Applies `Event::Stop` (state `processing`) and emits.
2. Calls `audio.stop()`, which returns the captured audio and either releases the device or leaves
   it open for the keep-ready period.
3. `audio_problem` rejects:
   - recordings shorter than `MIN_RECORDING_MS` (300 ms);
   - recordings whose absolute peak is below `SILENCE_PEAK` (1e-4), meaning digital silence;
   - recordings whose loudest 30 ms frame (`peak_frame_dbfs`) is below `SPEECH_FLOOR_DBFS`
     (−45 dBFS).

   Each rejection applies `AsrError` with a message through `fail`.
4. Copies a snapshot of the settings it needs. The language is `translate_source_lang` in
   Translate mode and `language` otherwise; `"auto"` becomes `None`.
5. Loads enabled dictionary entries and snippets from the store and builds the dictionary hint
   (`build_dictionary_hint`: enabled terms, deduplicated case-insensitively, comma-separated, at
   most 220 bytes).
6. Resamples to 16 kHz mono (`CapturedAudio::to_asr_rate`).
7. Locks `asr`:
   1. `ensure_model_loaded` (section 5.3) loads the selected model if needed; this is where the
      checksum is verified on first use.
   2. In Translate mode, `translate::check_translation_ready` and
      `translate::can_use_whisper_translate` decide whether whisper's built-in to-English
      translation is used.
   3. Sets the dictionary hint, calls `transcribe_with_translate(..., &asr_cancel)`, and clears
      the hint.
8. Calls `hotkeys::refresh_hook()`; Windows can silently drop a starved hook during a long CPU
   transcription.
9. Computes the real-time factor and records `measured_rtf` and `measured_backend` for the model
   with `update_facts`.
10. `AsrError::Cancelled` returns `Err("cancelled")` without a further state change (the cancel
    already moved the session to `cancelled`). Other errors and an empty transcript fail the
    session.
11. Mode-specific post-processing:
    - **Assistant**: applies `TranscriptReady` then `Inserted`, emits `assistant_voice_prompt`
      with `{ prompt }`, shows the main window, and returns a result with method `"assistant"`.
      Nothing is stored or inserted.
    - **Translate**:
      - With whisper-to-English, the transcript is already English. A `TranslationOutput` is built
        with engine `whisper-to-english`. No edited text exists, so the whisper output is both the
        raw transcript and the inserted text.
      - Otherwise `translate::translate_text_with` calls the local LLM (cancellable through
        `asr_cancel`). The translation becomes the edited text, the inserted text, and the
        history edit.
    - **Dictation**:
      1. `postprocess::apply` (fillers, punctuation, capitalization), then `apply_dictionary`,
         then `apply_snippets`. An exact whole-utterance snippet match produces the expansion
         and skips AI cleanup.
      2. If `ai_cleanup_mode` is not `"off"` and an LLM model is configured, `llm::run_cleanup`
         runs on the post-dictionary text. Dictionary and snippets are then reapplied to the LLM
         output.
      3. LLM errors fall back to the deterministic text; `Cancelled` aborts with `"cancelled"`.
      4. If AI output was produced but `save_ai_edits_in_history` is false, history stores the
         deterministic edit instead of the AI edit.
12. Re-locks `session`. If the generation changed or the state is no longer `processing` (it was
    cancelled meanwhile), the result is discarded. Otherwise it applies `TranscriptReady` (state
    `inserting`) and emits. A translation emits `translation_result`.
13. Stores history if `store_transcripts` is on and the mode is not Translate (or
    `save_translations_in_history` is on). The id is `h{unix-micros}-{counter}`. The raw
    transcript is always the recognizer output; the edit goes in `edited_text`. Then
    `apply_retention` runs.
14. `sanitize_for_insertion` (normalizes line breaks to `\n`, removes other control characters
    except tab, and trims trailing whitespace), then `inserter.insert`.
15. Maps the outcome to `Inserted`, `CopiedOnly` or `InsertError` (generation-guarded), sets the
    inserter's message if any, and emits (state `completed` or `failed`).
16. Logs a timing line to stderr and emits `dictation_result` with the full `DictationResult`.

### 4.4 Insertion on Windows (`WindowsInserter::insert`)

1. `inspect_foreground` classifies the foreground window:
   - no window;
   - Voxelle's own process;
   - a password field (UI Automation `CurrentIsPassword`);
   - a terminal or remote desktop (by window class);
   - an elevation mismatch (target elevated, Voxelle not).
2. `choose_strategy` picks one of three strategies:
   - `CopyOnly` for no target, Voxelle's own window, a password field, an elevation mismatch, or
     multi-line text into a terminal;
   - `Paste` for remote desktop, multi-line text, or text longer than `MAX_TYPED_CHARS` (800);
   - `Type` otherwise.
3. `wait_for_modifiers_released` waits up to 1.5 s for the user to release modifier keys (so a held
   push-to-talk Ctrl does not turn typed text into shortcuts). If the keys are still down it
   falls back to copy-only.
4. The strategy runs:
   - **Type**: `type_unicode` sends `KEYEVENTF_UNICODE` events in chunks of 200 input events
     with 2 ms pauses. Method `"typed"`. If Windows accepts only part of the events after some
     text has already been typed, the inserter falls back to copy-only with an explanation
     (pasting would duplicate the typed start). If nothing was typed yet, it falls back to
     pasting.
   - **Paste**:
     1. Reads the target's UI Automation value (if any).
     2. Snapshots the clipboard.
     3. Writes the text with the clipboard-history and cloud-clipboard exclusion formats, sends
        Ctrl+V, and waits `PASTE_SETTLE` (450 ms).
     4. Restores the clipboard only if its sequence number shows nobody else changed it.
     5. Checks through UI Automation that the value changed.

     Method `"clipboard-paste"`.
   - **CopyOnly**: `copy_to_clipboard` writes and reads the text back. Method `"clipboard-copy"`,
     outcome `copied-only`, with a message explaining why.

`InsertOutcome::Inserted` is only reported when the insertion was attempted through typing or a
paste; the UI must not claim insertion for `copied-only`.

### 4.5 Cancel, push-to-talk, and other entry points

- **Cancel** (Escape by default, active only while `session_active`): `dictation::cancel` applies
  `Cancel`, sets `asr_cancel`, aborts the capture (the mic is always released), and emits. A
  running transcription stops at whisper's next abort check. `stop` then sees `Cancelled` or a
  changed generation and discards its result.
- **Push-to-talk** (RightCtrl by default):
  - `PttPressed` starts a Dictation-mode session from idle or a terminal state.
  - `PttReleased` stops it, but cancels if the hold was shorter than `PTT_MIN_HOLD` (250 ms).
  - `PttChord` (another key pressed during the hold, so the key was part of a normal shortcut)
    cancels.
- **Translate and Assistant shortcuts** call `toggle_mode` with their mode. Both are unset by
  default.
- **UI**: the Home orb and Enter call `core.startDictation` / `core.stopDictation`; Esc calls
  `core.cancelDictation`. The Translation and Assistant pages call `start_translation` /
  `start_assistant_voice` and then `stop_dictation`.
- **Tray**: the "dictate" menu item calls `dictation::toggle` on a new thread.

### 4.6 Overlay

`overlay::sync(app, snapshot, generation)`:

- shows the overlay for `recording`, `processing` and `inserting`;
- on terminal states, hides it after `LINGER` (1600 ms) if no newer session started;
- on `idle`, hides it immediately.

The overlay window renders its label from the same `session_update` events
(`overlay/bars.ts::overlayLabel`). For `completed` it shows the copy hint whenever the snapshot
carries a message; the core sets a message only when the inserter returned one.

---

## 5. Module reference (Rust core)

This section lists each module's public surface and invariants. Private helpers are named only
where they matter for behavior.

### 5.1 `session` (`session/state.rs`, `session/mod.rs`)

- `SessionState`: `Idle`, `Recording`, `Processing`, `Inserting`, `Completed`, `Cancelled`,
  `Failed` (serialized lowercase). Methods: `is_terminal()` (the last three) and
  `mic_should_be_open()`.
- `Event`: `Start`, `Stop`, `TranscriptReady`, `Inserted`, `CopiedOnly`, `Cancel`,
  `DeviceError`, `AsrError`, `InsertError`, `Reset`.
- `transition(state, event) -> Result<SessionState, TransitionError>` allows exactly:

| From | Event | To |
|---|---|---|
| `Idle` or any terminal | `Start` | `Recording` |
| `Recording` | `Stop` | `Processing` |
| `Recording` | `Cancel` | `Cancelled` |
| `Recording` | `DeviceError` | `Failed` |
| `Processing` | `TranscriptReady` | `Inserting` |
| `Processing` | `Cancel` | `Cancelled` |
| `Processing` | `AsrError` | `Failed` |
| `Inserting` | `Inserted` or `CopiedOnly` | `Completed` |
| `Inserting` | `InsertError` | `Failed` |
| any terminal | `Reset` | `Idle` |

  Everything else is a `TransitionError`. Note that `AsrError` is also used by `stop` for
  failures before transcription (audio too short or silent, `audio.stop` errors).
- `Session`:
  - `new()`;
  - `apply(event)` increments `generation` on every successful `Start` and clears the volatile
    fields when entering `Idle` or `Recording`;
  - `state()`, `generation()`, `snapshot()`;
  - setters `set_message`, `set_level` (clamped to 0..1), `set_mic_ready`, `set_elapsed_ms`.
- `SessionSnapshot` (camelCase): `state`, `level`, `message`, `elapsedMs`, `micReady`,
  `generation`.

Invariants:

- The generation identifies one session. Every asynchronous follow-up (level monitor, stop
  pipeline, overlay linger) checks it before mutating state, so late work from an old session
  never affects a new one.
- There is never more than one session; `Start` is refused outside `Idle` and terminal states.

### 5.2 `dictation`

| Item | Description |
|---|---|
| `SESSION_EVENT = "session_update"`, `RESULT_EVENT = "dictation_result"` | Event names. |
| `DictationMetrics` | `start_latency_ms`, `first_audio_ms`, `mic_was_ready`, `audio_ms`, `model_load_ms`, `transcribe_ms`, `stop_to_transcript_ms`, `stop_to_insert_ms`, `real_time_factor`, `gpu`. |
| `DictationResult` | `history_id`, `transcript` (raw), `edited_text`, `language`, `insert` (`InsertResult`), `metrics`. |
| `start(app)` | `start_mode(app, Dictation)`. |
| `start_mode(app, mode)` | Section 4.1. |
| `cancel(app)` | Section 4.5. Errors if the state machine refuses `Cancel`. |
| `toggle(app)`, `toggle_mode(app, mode)` | Stop when recording; start when idle or terminal; ignore otherwise. |
| `stop(app)` | Section 4.3. Returns `Err("cancelled")` for discarded sessions; callers treat that string specially. |
| `ensure_model_loaded(st, asr, model_id, use_gpu)` | Section 5.3. Must be called with the `asr` guard held (it receives `&mut dyn SpeechBackend`). |
| `preload_selected_model(app)` | Background load and a 1 s warm-up tone transcription. Safe to call repeatedly; called at startup, after `select_model`, and from `update_settings` when the model or GPU preference changes. |

All of these block. They are called from the hotkey worker, from `spawn_blocking` via async
commands, or from dedicated threads, never from the main thread.

### 5.3 Model loading and `models`

`ensure_model_loaded`:

1. Requires a model id (`AsrError::NoModel`). Threads come from `asr::default_threads()`.
2. User-added ids (prefix `file:`) are resolved with `models::user_model` on every load, which
   re-checks that the file is a plain file inside the model folder with the GGML magic. There is no
   checksum for these files.
3. Catalog ids must be installed (exact size match). If `integrity_verified` is false, the file is
   checked for the GGML magic and verified with `verify_file` (size and SHA-256). Success records
   `integrity_verified` together with a file stamp; failure refuses to load.
4. Calls `asr.load(path, opts)`.

`models` public items:

| Item | Description |
|---|---|
| `CatalogEntry { id, name, file_name, size_bytes, sha256, multilingual, memory_mb }` | Pinned catalog record. |
| `CATALOG` | Six whisper.cpp quantized models (table below). |
| `MODEL_SOURCE_BASE` | `https://huggingface.co/ggerganov/whisper.cpp/resolve/main/`. |
| `MODEL_LICENSE` | License string shown in the UI. |
| `catalog_entry(id)` | Lookup. |
| `USER_MODEL_PREFIX = "file:"`, `UserModel` | User-added model files in the model folder. |
| `user_file_name(id)` | Rejects `/`, `\`, `:`, `..`, and names not ending in `.bin`. |
| `user_model(dir, id)` | A regular file of at least 1 MB, with GGML magic, that is not a catalog file name. |
| `user_models(dir)` | Enumerates user model files. |
| `resolve_path(dir, id)` | Path for a catalog or user id. |
| `remove_model_file(dir, id)` | Deletes the file for a catalog or user id. |
| `ModelInfo` | UI record: `id, name, purpose, locality, sizeBytes, memoryMb, languages, license, source, sha256, installed, path, selected, integrityVerified, measuredRtf, measuredBackend, userAdded`. |
| `ModelRuntimeFacts { integrity_verified, measured_rtf, measured_backend }` | Persisted in `model_facts`. |
| `model_path(dir, entry)`, `is_installed(dir, entry)` | `is_installed` requires the exact pinned size. |
| `describe(dir, selected, facts)` | Builds the `ModelInfo` list (catalog plus user files). For user files, `inspect_ggml_header` estimates memory as size × 1.5 and reads `n_vocab` (51864 means English-only) and the quantization type. |
| `sha256_file`, `hex`, `Verify { Ok, Missing, WrongSize, HashMismatch }`, `verify_file`, `has_ggml_magic` | Integrity helpers; GGML magic is `0x67676d6c`. |
| `LATENCY_TARGET_MS = 1000`, `reference_p50_ms(id, gpu)`, `recommend(installed, p50)` | `recommend` picks the largest installed model whose expected p50 meets the target, otherwise the fastest. |

Catalog:

| id | Size (bytes) | Memory (MB) | Multilingual |
|---|---|---|---|
| `whisper-base.en-q5_1` | 59,721,011 | 200 | no |
| `whisper-base-q5_1` | 59,707,625 | 200 | yes |
| `whisper-small.en-q5_1` | 190,098,681 | 500 | no |
| `whisper-small-q5_1` | 190,085,487 | 500 | yes |
| `whisper-medium-q5_0` | 539,212,467 | 1000 | yes |
| `whisper-large-v3-turbo-q5_0` | 574,041,195 | 1200 | yes |

Invariant: a catalog model never reaches the native loader without a SHA-256 match on the same
file (size plus mtime stamp).

### 5.4 `asr`

`asr/mod.rs`:

| Item | Description |
|---|---|
| `AsrError` | `NoModel`, `LoadFailed`, `Cancelled`, `Failed`. |
| `Capabilities` | `gpu_compiled`, `gpu_backend`, `gpu_active`, `streaming` (always false today), `multilingual`. |
| `LoadOptions { use_gpu, threads }` | Load parameters. |
| `Transcription { text, language }` | Output. |
| `CancelToken` | `Arc<AtomicBool>` with `cancel`, `reset`, `is_cancelled`, `flag_ptr` (for the C abort callback). Clones share the flag. |
| `SpeechBackend` trait | `load`, `transcribe` (default: no translation), `transcribe_with_translate`, `unload`, `capabilities`, `loaded_model`, `set_dictionary_hint`. Must be `Send`. |
| `join_segments` | Joins segment texts and drops bracketed or parenthesized annotations and `*...*` sound tags. |
| Re-exports | `WhisperBackend`, `GPU_COMPILED`, `GPU_BACKEND`, `default_threads`. |

`asr/whisper.rs`:

- `GPU_COMPILED = cfg!(feature = "gpu-vulkan")`; `GPU_BACKEND = Some("Vulkan")` in that build.
- `WhisperBackend::new()` installs whisper.cpp logging hooks.
- `load()`:
  - is a no-op if the same path is already loaded with the same requested GPU setting. The
    requested setting is tracked separately from `gpu_active`, so after a CPU fallback the failing
    GPU is not retried on every dictation;
  - errors if the file is missing;
  - when GPU is requested, tries GPU (with flash attention) and then CPU, reporting both errors
    if both fail;
  - keeps only the whisper state (not the context).
- `transcribe_with_translate()`:
  - refuses translation on English-only models;
  - validates the language code (2 to 5 lowercase ASCII letters) and forces `en` on English-only
    models;
  - uses greedy decoding (`best_of` 1) with no context and no timestamps;
  - passes the dictionary hint as the initial prompt (`set_dictionary_hint` replaces control
    characters with spaces, because an interior NUL would make whisper-rs panic);
  - suppresses non-speech tokens;
  - checks the cancel flag through whisper's abort callback;
  - drops segments with no-speech probability above `NO_SPEECH_DROP` (0.6);
  - reports the detected language.
- `default_threads()` is the available parallelism minus one, clamped to 1..=8.

Cancellation granularity: the integration test notes that whisper.cpp checks the abort hook
between the encoder pass and each decoder step, so a cancel during encoding takes effect when the
encoder pass ends.

`asr/wer.rs`: `normalize`, `word_errors(reference, hypothesis) -> (errors, words)`, `wer`.

### 5.5 `audio`

`audio/mod.rs`:

| Item | Description |
|---|---|
| `ASR_SAMPLE_RATE = 16000` | Recognizer input rate. |
| `AudioError` | `Unavailable`, `NoDevice`, `PermissionDenied`, `Disconnected`, `NotRecording`. |
| `InputDevice { id, name, is_default }` | Serialized camelCase. |
| `AudioCapture` trait | `list_input_devices`, `start(device_id)`, `stop() -> CapturedAudio`, `abort`, `level`, `is_capturing`, `disconnected`, `first_audio_ms`, `set_keep_open(Duration)`, `is_open`. |
| `CapturedAudio { pcm, sample_rate }` | `duration_ms()`, `to_asr_rate()`. |
| `downmix_into`, `level_from_samples`, `peak_frame_dbfs`, `SPEECH_FLOOR_DBFS = -45.0`, `resample` | DSP helpers. `resample` is a Blackman-windowed sinc resampler that uses a polyphase table when the reduced up-factor is at most 512. |

`watch_device_changes(callback)` (defined in `cpal_capture.rs`, called from `lib.rs` as
`audio::watch_device_changes`) registers the change callback with the capture service, starting
the service thread if needed.

`audio/cpal_capture.rs` (`CpalCapture`):

- All streams live on the single `voxelle-audio` service thread, because cpal streams are not
  `Send` on every host.
- Device opening:
  - "System default" (`None`) resolves to the concrete default endpoint;
  - a failed open is retried after 150 ms and 350 ms, then falls back to the default device;
  - `open_device_stream` tries the default configuration, then up to four ranked alternatives;
  - each device operation has a `DEVICE_TIMEOUT` of 6 s.
- The callback discards samples unless recording, records `first_audio_ms`, stores the level, and
  appends with `try_lock`. Stream errors `DeviceNotAvailable` and `StreamInvalidated` set
  `disconnected`.
- Keep-ready behavior:
  - `stop` keeps the stream open for the `set_keep_open` duration (`Idle(linger)`) when it is
    non-zero, otherwise closes it;
  - `start` reuses an idle open stream when available;
  - `abort` and `Drop` always close.
- Windows hot-plug: `IMMNotificationClient` on a COM MTA. Events are debounced; a stale idle
  stream for a changed device is invalidated so the next start reopens it.
- `list_input_devices` sorts the default device first, then by name.

Invariant: after `cancel`, a failure, or a disconnect, the microphone is released (`abort`).

### 5.6 `postprocess`

| Item | Description |
|---|---|
| `CleanupOptions { punctuation, auto_capitalize, remove_filler_words }` | From settings. |
| `CleanupOptions.english` | Set by `stop` to true when the detected language is English or unknown. |
| `apply(text, opts)` | When `remove_filler_words` is on, removes fillers. Fillers are uh, umm, erm, hmm and variants; when `english` is set, also um, er, ah and ahh (real words in other languages). A filler that ended a sentence moves its sentence end onto the previous word. Strips sentence punctuation when `punctuation` is false. Lowercases the first letter when `auto_capitalize` is false, preserving acronyms and the pronoun "I". |
| `DictionaryRule { spoken, term }`, `apply_dictionary(text, rules)` | Longest pattern first, case-insensitive, at word boundaries. A rule with `spoken` replaces that phrase with `term` (capitalized at sentence start). A term-only rule normalizes variants of the term (hyphen, space, and, for terms of at least 6 characters, collapsed spellings) to its exact spelling. |
| `SnippetRule { trigger, expansion }`, `SnippetMatch { Exact, Expanded, Unchanged }`, `apply_snippets(text, rules)` | Whole-utterance trigger (ignoring trailing punctuation) gives `Exact(expansion)`; otherwise inline replacement, dropping a following period when the expansion is a URL or email. `into_text()` returns the resulting text. |

Invariant: all of this is deterministic and local; none of it touches the raw transcript.

### 5.7 `insert`

| Item | Description |
|---|---|
| `InsertOutcome` | `Inserted`, `CopiedOnly`, `Failed` (serialized `inserted`, `copied-only`, `failed`). |
| `InsertResult { outcome, method, message }`, `InsertResult::failed(..)` | Result type. |
| `sanitize_for_insertion(text)` | Normalizes every line break (CRLF, lone CR, U+2028, U+2029) to `\n`, removes control characters except `\t` and `\n`, and trims trailing whitespace. Normalizing lone CRs matters because `choose_strategy`'s terminal rule looks for `\n`. |
| `copy_text(text)` | Sanitizes and copies (Windows). Errors on other platforms. |
| `TextInserter` trait | `insert(text) -> InsertResult`, `describe()`. |
| `UnsupportedInserter` | Always `Failed`. |
| `TargetKind`, `Target`, `Strategy`, `MAX_TYPED_CHARS`, `choose_strategy` | Platform-neutral strategy selection (section 4.4). |
| `WindowsInserter` (Windows) | Section 4.4. Terminal window classes: `ConsoleWindowClass`, `CASCADIA_HOSTING_WINDOW_CLASS`, `mintty`, `PuTTY`, `VirtualConsoleClass`, `org.wezfurlong.wezterm`, `Alacritty`. Remote desktop classes: `TscShellContainerClass`, `RAIL_WINDOW`, `vncviewer`. |

Invariants:

- Text is never typed into password fields, Voxelle's own window, or elevated windows from a
  non-elevated process.
- Multi-line text is never typed into terminals, where a newline would execute a command.
- The user's clipboard is restored after a paste unless something else changed it in the
  meantime.

### 5.8 `hotkeys`

`hotkeys/mod.rs`:

| Item | Description |
|---|---|
| `Mods`, `Binding::{Combo{mods,vk}, ModifierOnly{vk}, ModifierChord{mods}}`, `vk` constants (`MASK = 0xE8`), `ParseError`, `KEY_NAMES`, `RESERVED` (Enter, Tab, Backspace) | Shortcut model. |
| `parse_binding(s)`, `format_binding(b)`, `key_name(vk)`, `reserved_name(vk)` | Parsing accepts aliases (for example `CommandOrControl`, case-insensitive, spaces around `+`). Canonical modifier order is Ctrl, Win, Alt, Shift. |
| `Role` | `Toggle`, `PushToTalk`, `Cancel`, `Translate`, `Assistant` (UI labels "Hands-free", "Push to talk", "Cancel", "Translation", "Assistant"). Deserialized from the strings in `ShortcutRole` (`toggle`, `pushToTalk`, `cancel`, `translate`, `assistant`). |
| `check_allowed(role, binding)`, `check_allowed_with(role, binding, LayoutHotkeys)`, `layout_hotkeys()` | Rules (below). |
| `Bindings` | Five optional bindings. `from_settings` parses and validates each and rejects duplicates. |
| `canonicalize(&mut Settings)`, `repair(&mut Settings) -> Vec<String>` | Normalize stored strings; reset shortcuts that are no longer allowed (run at startup). |
| `Action` | `Toggle`, `Translate`, `Assistant`, `PttPressed`, `PttReleased`, `PttChord`, `Cancel`. |
| `Matcher::on_key(bindings, code, down, session_active) -> Outcome { actions, swallow, mask_win }` | Pure key matcher. Cancel fires only when `session_active`. |
| `SharedBindings = Arc<RwLock<Bindings>>` | Live bindings. |
| `start(app, bindings)` | Starts the worker and (Windows) the hook. Returns `Err` on other platforms. |
| `CAPTURE_EVENT = "shortcut_capture"`, `begin_capture(app, role)`, `end_capture()`, `refresh_hook()` | Shortcut recorder and hook refresh. |

Shortcut rules enforced by `check_allowed_with`:

- Refused:
  - known Windows system shortcuts;
  - Win on its own;
  - any Ctrl+Alt chord (AltGr);
  - Ctrl+Shift or Alt+Shift when this PC uses them to switch keyboard layout;
  - navigation keys with fewer than two modifiers (except for the Cancel role);
  - typing keys with fewer than two modifiers;
  - reserved keys.
- Allowed alone: function keys, Pause, ScrollLock and CapsLock.

`layout_hotkeys()` on Windows reads the installed layouts and `HKCU\Keyboard Layout\Toggle`. On
other platforms it assumes all layout chords are in use.

Defaults: Hands-free `Ctrl+Shift+Space`, Push to talk `RightCtrl`, Cancel `Escape`; Translation
and Assistant unset.

`hotkeys/windows.rs`:

- `install(bindings, send, probe)` stores a `HookCtx` in a `OnceLock` and starts
  `voxelle-key-hook`.
- `SetTimer` every `REHOOK_EVERY_MS` (30 s), and the thread message `WM_REHOOK` (posted by
  `refresh()`), call `reinstall`, which installs the new hook before removing the old one.
- `hook_proc` logic:
  1. Injected events pass through.
  2. While the recorder is active, every key goes to it and is swallowed.
  3. Key-ups owed for previously swallowed key-downs (`DRAIN`) are swallowed.
  4. Otherwise the matcher runs (with `try_*` locks).
- `mask_win()` injects VK 0xE8.

`hotkeys/capture.rs`: `CaptureUpdate` (tagged by `kind`, camelCase: `progress{keys}`,
`done{shortcut}`, `rejected{reason}`, `ended`, `dismissed`) and `Capture`:

- `new(role)` and `with_layouts`;
- `held()` and `on_key`;
- the shortcut is the largest set of keys held at once, evaluated when all keys are released;
- Escape on its own dismisses, except when recording the Cancel shortcut.

### 5.9 `net`

| Item | Description |
|---|---|
| `NetError` | `OfflineBlocked`, `NotAllowlisted`, `InvalidUrl`, `UnsupportedScheme`, `Cancelled`, `Request`, `Integrity`, `Io`. |
| `ValidatedUrl` | Parsed and approved URL. |
| `is_loopback_host(host)` | `localhost`, `127.0.0.1`, `::1`. |
| `guard_egress(offline, host, allowlist)` | Host-only check. |
| `guard_url(offline, url, allow_loopback, allowlist, allow_any_remote)` | Accepts only http and https. Loopback hosts are allowed (even offline) when `allow_loopback` is set. Remote hosts require `offline = false`, https, and an allowlist match (`*.` suffix patterns) or `allow_any_remote`. |
| `MODEL_DOWNLOAD_HOSTS` | `huggingface.co`, `*.huggingface.co`, `*.hf.co`, `cas-bridge.xethub.hf.co`. |
| `download_file_verified(offline, url, dest, expected_size, expected_sha256, max_bytes, cancel, progress)` | Guards the URL with `MODEL_DOWNLOAD_HOSTS`. Downloads to `<dest>.part` with WinHTTP in 64 KB reads, enforcing `max_bytes` and checking `cancel`; any non-2xx final status is an error. Then checks size and SHA-256 and renames over the destination (no delete first, so a failed rename keeps the old file). Returns the hex SHA-256. Errors on non-Windows platforms. |

The module is the intended single gate for network egress. The LLM client (`llm`) uses
`guard_url` for its endpoint but performs its own HTTP through `reqwest`.

### 5.10 `storage`

`storage/mod.rs` defines `Settings` (section 7.2), `HistoryEntry { id, created_at, raw_transcript,
edited_text, duration_ms, language }`, and `Settings::keep_mic_ready() -> Duration`
(`u32::MAX` means until quit).

`storage/db.rs` defines `Store` (section 7.1 for the schema).

| Group | Methods |
|---|---|
| Connection | `open(path)`, `open_in_memory()`, `schema_version()` |
| Settings | `load_settings()`, `save_settings()` (single JSON row) |
| History | `insert_history`, `list_history`, `get_history_entry`, `set_edit`, `delete_history`, `clear_history` (also runs `VACUUM` and a WAL checkpoint), `purge_older_than`, `search_history` |
| Model facts | `load_model_facts`, `save_model_facts` |
| Vocabulary | `upsert_vocab_word`, `vocab_seen`, `replace_vocab_suggestions(words, reset_at)` (transactional; a no-op if the profile was deleted meanwhile), `set_vocab_status`, `list_vocab_words`, `get_vocab_word`, `search_vocab_words`, `delete_vocab_profile` (sets `kv_meta.vocab_reset_at`, then `VACUUM`), `list_history_for_vocab`, `recent_history_for_vocab(limit)` |
| Audit / meta | `append_audit_log`, `list_audit_log(limit)`, `get_meta`, `set_meta` |
| Snippets | `list_snippets`, `upsert_snippet` (new ids `snip-{nanos}`), `delete_snippet` |
| Dictionary | `list_dictionary_entries`, `upsert_dictionary_entry` (new ids `dict-{nanos}`), `delete_dictionary_entry` |

Types: `Snippet`, `DictionaryEntry`, `VocabWord`, `AuditRecord`, and `file_stamp(path)`, which
returns `(size, mtime_secs)`.

Invariant: `history.raw_transcript` cannot be updated. A database trigger aborts any
`UPDATE OF raw_transcript`, and `set_edit` writes only `edited_text`.

### 5.11 `llm`

| Item | Description |
|---|---|
| `LlmError` | `Blocked`, `NoModel`, `Cancelled`, `Request`, `InvalidResponse`. |
| `ProviderKind` | `Ollama` or `OpenAiCompat` (`"openai-compat"`). |
| `LlmConfig { kind, endpoint, model }`, `from_settings` | From `llm_provider_kind`, `llm_endpoint`, `llm_model`. |
| `validate_endpoint` | `guard_url(false, endpoint, true, &[], false)`: since the allowlist is empty and remote hosts are not allowed, only loopback endpoints pass. |
| `LlmHealth { reachable, is_local, models, error }`, `CleanupResult { text, latency_ms, is_local }` | Result types. |
| `CleanupAction` | `Light` (`"light"` or `"cleanup"`), `Full`, `Concise`, `Professional`, `Casual`; `parse`. |
| `LlmProvider` trait | `is_local()`, `complete(system, user, cancel)`. No tool interface exists on this trait. |
| `HttpLlmProvider::new(cfg)`, `health_check()` | Health uses `/api/tags` (Ollama) or `/v1/models` (OpenAI-compatible). |
| `complete` | Ollama `/api/chat` with streaming NDJSON, or OpenAI-compatible `/v1/chat/completions` without streaming. Limits and guards: `no_proxy`, redirects disabled, connect timeout 5 s, read timeout 180 s, whole-request timeout 360 s, 4096 tokens requested (`num_predict` / `max_tokens`), 64 KB output cap. A reply cut off at the length limit, or an Ollama stream that ends without `done`, is an error rather than a partial answer. Polls cancellation every 35 ms and strips `<think>` blocks (an unclosed one drops the rest). |
| `cleanup_system_prompt(action, custom)`, `run_cleanup(provider, action, text, custom, cancel)` | The transcript is wrapped in `<transcript>` tags. |
| `cleanup_history_entry(store, provider, id, text, action, custom, cancel)` | Runs cleanup and writes only `edited_text`. |

### 5.12 `translate`

- `TranslateError`: `MissingModel`, `Cancelled`, `Failed`.
- `TranslationOutput`: `source_text`, `translated_text`, `source_language`, `target_language`,
  `engine_used`, `latency_ms`, `is_local`.
- `language_name(code)` gives the display name used in prompts.
- `can_use_whisper_translate(engine, target, multilingual)` is true when the target is `en`, the
  model is multilingual, and the engine is `auto` or `whisper-to-english`.
- `check_translation_ready(engine, target, multilingual, llm_model)` errors when neither path is
  possible.
- `translate_text_with(provider, text, src, tgt, cancel)` performs LLM translation.

### 5.13 `vocab`

| Item | Description |
|---|---|
| `CountItem`, `SpeechCoachReport` | Speech report types. |
| `analyze_history(entries)` | Uses raw transcripts only. Computes word counts, type/token ratio, sentence statistics, top words, fillers, vague words, and repeated bigrams (at least 2 occurrences). |
| `Lexicon::load(_dict_dir)` | Loads the embedded lexicon (`builtin_lexicon.tsv.gz`) and uncommon-word list once (`OnceLock`). The directory argument is ignored. Exposes `files`, `entry_count`, `contains_word`, `find`. |
| `DictionaryFile { file_name, entry_count, error }` | Returned by `vocab_dictionaries`. |
| `discover_words(store, lexicon, register, provider, cancel)` | Uses the latest 500 history entries. Excludes known, dismissed and previously seen words, matches candidates by trigger words and topic cues, ranks up to 3 related words, and fills up to `BATCH_SIZE` (6) with practice words. An optional LLM may only add example sentences, which are validated. Publishes with `replace_vocab_suggestions`. |

Registers handled by the code: `any`, `everyday`, `literary`, `technical`, `advanced`
(uncommon words). The UI also offers `academic` and `historical`; how the discovery code treats
those two values was not confirmed and they may behave like `any`.

### 5.14 `policy`

| Item | Description |
|---|---|
| `MAX_TOOL_CALLS_PER_TURN = 5`, `MAX_TOOL_OUTPUT_BYTES = 32 * 1024`, `APPROVAL_TTL = 120 s` | Limits. |
| `RiskTier` | `Read`, `Write`, `Destructive`, `External`. |
| `ApprovalRequest { token, tool_name, args, args_hash, rendered_args, risk }` | Pending approval sent to the UI. |
| `PolicyDecision` | `Allow`, `Deny(reason)`, `NeedsApproval(ApprovalRequest)`. |
| `PolicyEngine::new()` | Holds pending approvals. |
| `tool_risk(name)` | Read: `search_transcripts`, `get_transcript`, `search_vocabulary`, `get_word_details`, `get_speech_coach_summary`, `list_approved_folders`, `read_approved_file`. Write: `save_vocabulary_word`. Every other name: `None` (denied). |
| `hash_args(tool, args)` | SHA-256 of `tool + "\n" + JSON(args)`. |
| `authorize(store, tool, args, allow_auto_writes, approval_token)` | Logs every decision to `policy_audit_log`. A supplied token must match (single use, not expired, same tool and argument hash) or the call is denied. Read is allowed. Write is allowed when `allow_auto_writes`; otherwise `NeedsApproval` with a fresh token. Unknown tools are denied. |
| `is_forbidden_path(path, forbidden_roots)` | Refuses paths containing `.ssh`, `.gnupg`, `.aws`, `id_rsa`, `id_ed25519`, `voxelle.db` (and `-wal`, `-shm`), `.env`, `settings.local.json` (substring match), or inside a forbidden root. |
| `resolve_approved_path(requested, approved, forbidden_roots)` | Runs these checks in order: (1) lexical normalization, which rejects relative paths, `\\.\` and `\\?\` prefixes, `:` inside components (alternate data streams), and `..` above the root; (2) a lexical containment check against the approved roots before any filesystem access, so UNC or device paths never cause I/O; (3) canonicalization; (4) the forbidden check; (5) a re-check of containment against the canonical approved root (directory, or exact file); (6) a regular-file check. Steps 1 to 5 return one shared message, so missing and outside files look the same; step 6 has its own message. |
| `validate_approved_entry(path, forbidden_roots)` | Validates a folder or file before it is added to `approved_folders`. |
| `cap_output(text)` | Truncates tool output to `MAX_TOOL_OUTPUT_BYTES`. |

### 5.15 `assistant`

| Item | Description |
|---|---|
| `ToolTraceEntry { tool, decision, summary }`, `AssistantReply { answer, trace, pending_approval, is_local }` | Reply types. |
| `ToolContext { store, approved_folders, forbidden_roots }` | What tools may touch. |
| `execute_tool(ctx, name, args, ...)` | Implements: `search_transcripts` (limit at most 20), `get_transcript` (accepts "latest" and similar), `search_vocabulary` (limit at most 25), `get_word_details`, `save_vocabulary_word`, `get_speech_coach_summary`, `list_approved_folders`, `read_approved_file`. Output is capped. |
| `parse_tool_call(text)` | Extracts a `{ "tool": ..., "args": ... }` JSON object from model output. |
| `run_assistant_turn(provider, policy, ctx, prompt, selected_context, approved_call, cancel)` | See below. |
| `read_readable_file` | Reads approved files up to 16 MB. Supports plain text, `.docx` (minimal ZIP reader) and `.pdf` (flate streams), with 2 MB decompression caps, and rejects binary content. |

`run_assistant_turn`:

1. Wraps selected context in `<untrusted_context>` and the request in `<user_request>`.
2. If `approved_call` is present, executes it first through `authorize` with the token.
3. Loops at most `MAX_TOOL_CALLS_PER_TURN` times. Each tool result goes back in
   `<untrusted_tool_result>`. A `NeedsApproval` decision ends the turn with `pending_approval`.
   Denials are returned to the model in `<policy_denied>`. Repeated identical calls are skipped.

Invariant: the model cannot approve its own write. Approval tokens are issued to the UI, bound
to the tool and argument hash, single-use, and expire after 120 s.

### 5.16 `mcp`

| Item | Description |
|---|---|
| `DEFAULT_MCP_PORT = 3847`, `MAX_MCP_REQUEST_BYTES = 64 KB`, protocol version `2024-11-05` | Constants. |
| `EXPOSED_MCP_TOOLS` | `search_transcripts`, `get_transcript`, `search_vocabulary`, `get_word_details`, `save_vocabulary_word`, `get_speech_coach_summary`. File tools are not exposed. |
| `McpStatus { running, port, endpoint, token, allow_writes }` | UI status. |
| `generate_token`, `get_or_create_token(store)`, `regenerate_token(store)` | Bearer token stored in `kv_meta` under `mcp_token`. |
| `resolve_default_db_path()` | `VOXELLE_DATA_DIR` if set; else `%APPDATA%\com.voxelle.app\voxelle.db` (Windows), `~/Library/Application Support/com.voxelle.app/voxelle.db` (macOS), or `$XDG_DATA_HOME` or `~/.local/share` + `/com.voxelle.app/voxelle.db` (Linux). |
| `run_stdio_from_env(allow_writes_flag)` | Opens the database; writes are allowed if the flag or `settings.mcp_allow_writes` is set. |
| `run_stdio`, `handle_json_rpc_line`, `handle_json_rpc_value` | JSON-RPC: `initialize`, `ping`, `tools/list`, `resources/list`, `prompts/list`, `tools/call`. Notifications get no reply. |
| `handle_tool_call` | Enforces `EXPOSED_MCP_TOOLS` (audited as `mcp:<name>`), runs `execute_tool` with an empty `approved_folders`, and reports `NeedsApproval` as "writes disabled". |
| `McpHttpHandle` (`port`, `set_allow_writes`, `stop`, `Drop`) and `start_http(port, store, policy, allow_writes)` | Loopback HTTP server on `127.0.0.1`. |

HTTP request checks, in order:

| Check | Failure status |
|---|---|
| `Host` header is `127.0.0.1`, `localhost` or `[::1]`, with or without the port (`validate_host_header`) | 403 |
| If present, `Origin` header is an http loopback origin (`validate_origin_header`) | 403 |
| `Authorization: Bearer <token>`, compared with `constant_time_eq` | 401 |
| Path is `/mcp` or `/` | 404 |
| Method is POST | 405 |
| Body at most 64 KB | 413 |

In addition, the request line and each header line are capped at 8 KB (`MAX_HTTP_LINE_BYTES`);
an over-long line drops the connection. More than 64 headers gets 431. Each connection has a
15 s overall timeout (`HTTP_CONNECTION_TIMEOUT`). A successful request gets 200, or 204 for a
notification. CORS headers echo only a validated
loopback origin.

### 5.17 `overlay` and `tray`

- `overlay::create(app)` builds the `overlay` window: 260×52 page `overlay.html`, transparent,
  always on top, not focusable, ignoring cursor events, positioned bottom-center 72 px above the
  primary monitor's work area. `overlay::sync` is described in section 4.6.
- `tray::show_main(app)` shows and focuses the main window.
- `tray::create(app)` sets up:
  - tray menu items "open", "dictate" (toggle) and "quit";
  - left click shows the main window;
  - `CloseRequested` on the main window hides to the tray when `close_to_tray` is on, and
    otherwise exits.

### 5.18 `commands`

Every IPC command lives here (section 6). Shared helpers: `blocking(f)` runs `f` on Tauri's
blocking pool, and `open_folder_in_os` uses `explorer`, `open`, or `xdg-open`.

Behavior worth knowing:

- `update_settings(patch)`:
  1. Merges a JSON patch into the current settings, rejecting unknown keys and non-object
     patches.
  2. Canonicalizes and validates shortcuts (`Bindings::from_settings`).
  3. Persists before applying anything.
  4. Swaps the live bindings, mirrors `mcp_allow_writes` into a running HTTP server, and updates
     the mic keep-ready duration.
  5. Re-preloads the model when the selected model or GPU preference changed.
- `set_history_edit(id, edited_text)` stores `None` when the edit is empty or equal to the raw
  transcript.
- `export_history` writes `voxelle-history-YYYYmmdd-HHMMSS.json` (`{ format, version: 1,
  exportedAt, entries }`) to the user's Downloads folder.
- `download_model`:
  1. Requires `consent = true` and refuses concurrent downloads (`download_active`).
  2. Downloads through `net::download_file_verified`, emitting `model_download_progress` at most
     every 120 ms.
  3. Checks the GGML magic and records `integrity_verified`.
- `remove_model` clears the selection (saving settings) and releases the `settings` lock before
  unloading the backend, then deletes the file and resets `integrity_verified`.
- `benchmark_models` holds `asr` for the whole run:
  1. Transcribes a 2 s 220 Hz tone with each installed model.
  2. Records RTF = elapsed / 2000 ms and the backend.
  3. Restores the previously selected model.
  4. Recommends with `models::recommend`, using RTF × 5000 as the expected p50 in milliseconds.
- `vocab_discover` refuses while `vocab_paused`. `vocab_set_status` increments `practice_count`
  when the status is `practiced`.
- `pick_approved_paths` (Windows) opens `IFileOpenDialog` on an STA thread, then validates each
  pick with `validate_approved_entry`.
- `mcp_start_http(port)` requires a port of at least 1024, replaces any running server, and
  persists `mcp_http_enabled` and the port. `build_mcp_status` returns the bearer token to the UI.

---

## 6. IPC reference

### 6.1 Conventions

- Rust command arguments are snake_case. Tauri maps them to camelCase keys on the JavaScript side
  (for example `edited_text` becomes `editedText`), which is what `bridge.ts` sends.
- Every command returns `Result<T, String>` or a plain value. Errors reach JavaScript as a rejected
  promise whose value is the string. `bridge.ts` passes it through; `useCore`/`errorText` turn it
  into text.
- `stop_dictation` and several UI paths reject with the exact string `"cancelled"` when a session
  was cancelled; the UI suppresses that message.
- "Async" means the Rust function is `async` (it runs off the main thread, usually through
  `blocking`). "Sync" commands run on the main thread and must stay fast.
- Outside Tauri (`isTauri()` false), every `core.*` call rejects with `CoreNotConnected`, and
  every `on*` subscription is a no-op.

### 6.2 Commands

All 54 commands registered in `generate_handler!`, in registration order. The Rust function is
`commands::<name>` in every case.

| Command | JS wrapper (`core.*`) | Arguments | Returns | Kind |
|---|---|---|---|---|
| `get_session_snapshot` | `getSessionSnapshot` | none | `SessionSnapshot` | sync |
| `start_dictation` | `startDictation` | none | `void` | async |
| `stop_dictation` | `stopDictation` | none | `DictationResult` | async |
| `cancel_dictation` | `cancelDictation` | none | `void` | async |
| `get_settings` | `getSettings` | none | `Settings` | sync |
| `update_settings` | `updateSettings` | `patch: Partial<Settings>` | `Settings` | sync |
| `list_models` | `listModels` | none | `ModelInfo[]` | sync |
| `select_model` | `selectModel` | `id` | `void` | sync |
| `verify_model` | `verifyModel` | `id` | `boolean` | async |
| `asr_capabilities` | `asrCapabilities` | none | `AsrCapabilities` | async |
| `get_history` | `getHistory` | none | `HistoryEntry[]` | sync |
| `delete_history_entry` | `deleteHistoryEntry` | `id` | `void` | sync |
| `clear_history` | `clearHistory` | none | `number` (rows deleted) | sync |
| `list_input_devices` | `listInputDevices` | none | `InputDevice[]` | async |
| `copy_text` | `copyText` | `text` | `void` | sync |
| `set_history_edit` | `setHistoryEdit` | `id`, `editedText: string \| null` | `HistoryEntry` | sync |
| `get_model_dir` | `getModelDir` | none | `string` | sync |
| `open_model_folder` | `openModelFolder` | none | `void` | sync |
| `export_history` | `exportHistory` | none | `string` (file path) | sync |
| `storage_info` | `storageInfo` | none | `StorageInfo` | sync |
| `start_shortcut_capture` | `startShortcutCapture` | `role: ShortcutRole` | `void` | sync |
| `cancel_shortcut_capture` | `cancelShortcutCapture` | none | `void` | sync |
| `download_model` | `downloadModel` | `id`, `consent: boolean` | `void` | async |
| `cancel_model_download` | `cancelModelDownload` | none | `void` | sync |
| `remove_model` | `removeModel` | `id` | `void` | async |
| `benchmark_models` | `benchmarkModels` | none | `BenchmarkReport` | async |
| `llm_health` | `llmHealth` | none | `LlmHealth` | async |
| `run_cleanup` | `runCleanup` | `historyId: string \| null`, `text`, `action` | `CleanupResult` | async |
| `cancel_llm` | `cancelLlm` | none | `void` | sync |
| `start_translation` | `startTranslation` | none | `void` | async |
| `translate_text` | `translateText` | `text`, `sourceLang`, `targetLang` | `TranslationOutput` | async |
| `vocab_report` | `vocabReport` | none | `SpeechCoachReport` | async |
| `vocab_list` | `vocabList` | `status: string \| null` | `VocabWord[]` | sync |
| `vocab_discover` | `vocabDiscover` | none | `VocabWord[]` | async |
| `vocab_set_status` | `vocabSetStatus` | `word`, `status` | `boolean` | sync |
| `vocab_delete_profile` | `vocabDeleteProfile` | none | `number` | sync |
| `vocab_dictionaries` | `vocabDictionaries` | none | `DictionaryFile[]` | async |
| `open_dictionary_folder` | `openDictionaryFolder` | none | `void` | sync |
| `start_assistant_voice` | `startAssistantVoice` | none | `void` | async |
| `run_assistant` | `runAssistant` | `prompt`, `selectedContext`, `approvedTool`, `approvedArgs`, `approvalToken` (the wrapper builds the last three from an optional `approval` object) | `AssistantReply` | async |
| `insert_assistant_text` | `insertAssistantText` | `text` | `InsertResult` | async |
| `validate_approved_path` | `validateApprovedPath` | `path` | `string` (normalized path) | sync |
| `pick_approved_paths` | `pickApprovedPaths` | `folders: boolean` | `string[]` | async |
| `list_audit_log` | `listAuditLog` | none | `AuditRecord[]` (latest 50) | sync |
| `mcp_status` | `mcpStatus` | none | `McpStatus` | sync |
| `mcp_start_http` | `mcpStartHttp` | `port: number \| null` | `McpStatus` | sync |
| `mcp_stop_http` | `mcpStopHttp` | none | `McpStatus` | sync |
| `mcp_regenerate_token` | `mcpRegenerateToken` | none | `McpStatus` | sync |
| `list_snippets` | `listSnippets` | none | `Snippet[]` | sync |
| `upsert_snippet` | `upsertSnippet` | `id: string \| null`, `trigger`, `expansion`, `enabled` | `Snippet` | sync |
| `delete_snippet` | `deleteSnippet` | `id` | `boolean` | sync |
| `list_dictionary_entries` | `listDictionaryEntries` | none | `DictionaryEntry[]` | sync |
| `upsert_dictionary_entry` | `upsertDictionaryEntry` | `id: string \| null`, `spoken`, `term`, `enabled` | `DictionaryEntry` | sync |
| `delete_dictionary_entry` | `deleteDictionaryEntry` | `id` | `boolean` | sync |

Wrappers that exist in `bridge.ts` but are not called by any component at the time of writing:
`getSessionSnapshot`, `storageInfo`, `openDictionaryFolder`, `insertAssistantText`.

### 6.3 Events

| Event | Payload | Emitter | Bridge subscriber | UI listeners |
|---|---|---|---|---|
| `session_update` | `SessionSnapshot` | `dictation::emit` (every state, level, and message change) | `onSessionUpdate` | `App.tsx` (`setSnapshot`); `overlay/Overlay.tsx` |
| `dictation_result` | `DictationResult` | end of `dictation::stop` (Dictation and Translate modes; not Assistant) | `onDictationResult` | `App.tsx` (`setLastResult`) |
| `translation_result` | `TranslationOutput` | `dictation::stop` in Translate mode | `onTranslationResult` | `App.tsx` (`setLastTranslation`, `setTranslationSource`) |
| `assistant_voice_prompt` | `{ prompt: string }` | `dictation::stop` in Assistant mode | `onAssistantVoicePrompt` | `sections/Assistant.tsx` (fills the prompt and runs it) |
| `audio_devices_changed` | none (`()`) | `lib.rs` setup via `audio::watch_device_changes` | `onAudioDevicesChanged` | `sections/Settings.tsx` (reloads the device list) |
| `model_download_progress` | `DownloadProgress { id, downloadedBytes, totalBytes }` | `commands::download_model` | `onModelDownloadProgress` | `sections/ModelManager.tsx` |
| `shortcut_capture` | `ShortcutCaptureUpdate` (`kind`: `progress`, `done`, `rejected`, `ended`, `dismissed`) | `hotkeys::begin_capture` emitter thread and idle watch | `onShortcutCapture` | `components/ShortcutRecorder.tsx` |
| `cleanup_result` | `AsyncCleanupEvent` (TS type only) | **nothing in the Rust core emits this event** | `onCleanupResult` | `App.tsx` (`applyCleanupEdit`); currently never fires |

Event listeners only exist in a window that subscribed. `assistant_voice_prompt` is handled only
while the Assistant section is mounted. The core calls `tray::show_main` but does not switch the
UI section, so a voice prompt spoken while another section is open is not picked up by the
Assistant view. This was inferred from the code, not observed.

---

## 7. Data model

### 7.1 SQLite schema

The database file is `voxelle.db` in Tauri's app data directory (section 7.3). Connections set
`busy_timeout = 3000`, `journal_mode = WAL`, and `foreign_keys = ON`. The schema version is
`PRAGMA user_version`; migrations run in order on open, and a database with a newer version than
the app knows is refused.

**Version 1**

| Table | Columns | Notes |
|---|---|---|
| `settings` | `id INTEGER PRIMARY KEY CHECK (id = 1)`, `json TEXT` | One row holding the serialized `Settings`. |
| `history` | `id TEXT PRIMARY KEY`, `created_at TEXT`, `raw_transcript TEXT`, `edited_text TEXT NULL`, `duration_ms INTEGER`, `language TEXT NULL` | Index `history_created_at`. Trigger `history_raw_immutable` (`BEFORE UPDATE OF raw_transcript`) raises ABORT. |
| `model_facts` | `model_id TEXT PRIMARY KEY`, `verified_size`, `verified_mtime`, `measured_rtf`, `measured_backend` | The verification stamp survives restarts only if the file is unchanged. |

**Version 2**

| Table | Columns | Notes |
|---|---|---|
| `vocab_words` | `word TEXT PRIMARY KEY`, `lemma`, `pos`, `definition`, `register`, `example`, `original_phrase`, `reason`, `differences`, `status`, `practice_count`, `updated_at` | Index `vocab_status`. Statuses used: `suggested`, `saved`, `known`, `learned`, `practiced`, `dismissed`. |
| `policy_audit_log` | `id INTEGER PRIMARY KEY AUTOINCREMENT`, `created_at`, `tool_name`, `args_sha256`, `decision`, `reason` | Stores the argument hash, never the arguments. |
| `kv_meta` | `key TEXT PRIMARY KEY`, `value TEXT` | Holds `mcp_token` and `vocab_reset_at`, among others. |

**Version 3**

- Adds `vocab_words.ai_example INTEGER DEFAULT 0` (example sentence came from the LLM).
- Creates `vocab_seen(word TEXT PRIMARY KEY, batch)`, seeded from the words currently suggested.
  Discovery uses it to avoid repeating words across batches.

**Version 4**

| Table | Columns | Notes |
|---|---|---|
| `snippets` | `id TEXT PRIMARY KEY`, `trigger TEXT COLLATE NOCASE UNIQUE`, `expansion`, `enabled`, `created_at`, `updated_at` | Triggers are unique case-insensitively. |
| `personal_dictionary` | `id TEXT PRIMARY KEY`, `spoken`, `term`, `enabled`, `created_at`, `updated_at` | Unique index on `(lower(spoken), lower(term))`. `spoken` may be empty (term-only entry). |

### 7.2 `Settings`

Serialized camelCase with `#[serde(default)]`, so missing fields take their defaults when an older
row is loaded. The TypeScript mirror is `Settings` in `src/ipc/types.ts`.

| Field (Rust / JS) | Default | Meaning | Edited in UI |
|---|---|---|---|
| `language` / `language` | `"auto"` | Recognition language or auto-detect. | Settings |
| `punctuation` | `true` | Keep sentence punctuation. | Settings |
| `auto_capitalize` / `autoCapitalize` | `true` | Keep first-letter capitalization. | Settings |
| `remove_filler_words` / `removeFillerWords` | `false` | Strip fillers. | Settings |
| `store_transcripts` / `storeTranscripts` | `true` | Save history. | Settings |
| `save_translations_in_history` / `saveTranslationsInHistory` | `false` | Store voice translations. | Settings |
| `save_ai_edits_in_history` / `saveAiEditsInHistory` | `false` | Store AI rewrites as the history edit. | Settings |
| `retention_days` / `retentionDays` | `None` | Auto-delete older history; `None` keeps forever. | not exposed |
| `prefer_gpu` / `preferGpu` | `GPU_COMPILED` | Request GPU loading. | Settings |
| `input_device_id` / `inputDeviceId` | `None` | Microphone; `None` is the system default. | Settings |
| `keep_mic_ready_secs` / `keepMicReadySecs` | `0` | Keep the mic open after a dictation; `u32::MAX` (4294967295) until quit. UI offers 0, 60, 300, 1800, until quit. | Settings |
| `close_to_tray` / `closeToTray` | `true` | Close hides to tray. | Settings |
| `model_dir` / `modelDir` | `None` | Model folder override. | not exposed |
| `selected_speech_model_id` / `selectedSpeechModelId` | `None` | Selected model (catalog id or `file:` id). | Models (via `select_model`) |
| `toggle_hotkey` / `toggleHotkey` | `"Ctrl+Shift+Space"` | Hands-free shortcut. | Settings |
| `push_to_talk_hotkey` / `pushToTalkHotkey` | `"RightCtrl"` | Push-to-talk shortcut. | Settings |
| `cancel_hotkey` / `cancelHotkey` | `"Escape"` | Cancel shortcut (active only during a session). | Settings |
| `offline_mode` / `offlineMode` | `true` | Intended global offline switch. **No runtime code reads it** (section 9.3). | not exposed |
| `ai_cleanup_mode` / `aiCleanupMode` | `"off"` | Automatic LLM cleanup after dictation. UI offers `off`, `light`, `full`; the core also parses `cleanup`, `concise`, `professional`, `casual`. | Settings |
| `llm_provider_kind` / `llmProviderKind` | `"ollama"` | `ollama` or `openai-compat`. | Settings |
| `llm_endpoint` / `llmEndpoint` | `"http://127.0.0.1:11434"` | Must be loopback. | Settings |
| `llm_model` / `llmModel` | `""` | Empty disables LLM features. | Settings |
| `cleanup_prompt` / `cleanupPrompt` | `""` | Extra style instruction for cleanup. | Settings |
| `translate_hotkey` / `translateHotkey` | `None` | Voice translation shortcut. | Translation |
| `translate_source_lang` / `translateSourceLang` | `"auto"` | Source language. | Translation |
| `translate_target_lang` / `translateTargetLang` | `"en"` | Target language. | Translation |
| `translate_engine` / `translateEngine` | `"auto"` | `auto`, `whisper-to-english`, `local-llm`. | Translation |
| `vocab_paused` / `vocabPaused` | `false` | Stop Word Coach analysis. | Word Coach |
| `vocab_register` / `vocabRegister` | `"any"` | Preferred register. | Word Coach |
| `assistant_hotkey` / `assistantHotkey` | `None` | Voice assistant shortcut. | Assistant |
| `approved_folders` / `approvedFolders` | `[]` | Folders and files the assistant may read. | Assistant |
| `mcp_http_enabled` / `mcpHttpEnabled` | `false` | Start the HTTP MCP server at launch. | Assistant (via `mcp_start_http`/`mcp_stop_http`) |
| `mcp_http_port` / `mcpHttpPort` | `3847` | HTTP MCP port. | Assistant |
| `mcp_allow_writes` / `mcpAllowWrites` | `false` | Allow `save_vocabulary_word` over MCP. | Assistant |

`update_settings` accepts any of these keys. It validates shortcut fields, but it does not
validate `approved_folders` entries. The UI validates paths before adding them, and tools
re-validate every path at use time through `resolve_approved_path`.

### 7.3 File locations

| Data | Location | Source |
|---|---|---|
| Database | `app_data_dir()/voxelle.db`; on Windows `%APPDATA%\com.voxelle.app\voxelle.db` | `lib.rs` setup; `mcp::resolve_default_db_path` uses the same path. |
| Models (default) | `app_local_data_dir()/models`; on Windows `%LOCALAPPDATA%\com.voxelle.app\models` | `lib.rs` setup; overridable by `settings.model_dir`. |
| Catalog model file names | `ggml-*.bin` per `CatalogEntry::file_name` | `models::CATALOG` |
| Partial downloads | `<model file>.part` next to the destination | `net::download_file_verified` |
| History export | user's Downloads folder, `voxelle-history-YYYYmmdd-HHMMSS.json` | `commands::export_history` |
| "Dictionary folder" | `<model_dir>/dictionaries` (opened by `open_dictionary_folder`; not read by the lexicon) | `commands::open_dictionary_folder` |
| Benchmark results | `bench/results/asr-latest.jsonl` | `scripts/bench-asr.ps1` |
| Corpus audio | `bench/corpus/audio/<id>.wav` (git-ignored) | `bench/corpus/make-corpus.ps1` |

Recordings are not written to disk. Audio stays in memory for the duration of one dictation.

---

## 8. Frontend architecture

### 8.1 Build and entry points

- Vite builds two pages (`index.html` → `src/main.tsx`, `overlay.html` → `src/overlay/main.tsx`)
  into `dist/` with `base: "./"`, `target: es2021`, and no source maps.
- The dev server is pinned to port 5173 (`strictPort`) to match `tauri.conf.json`.
- Fonts (Inter, JetBrains Mono) are bundled through `@fontsource-variable/*`; nothing is fetched
  at runtime.
- Each HTML file carries a CSP meta tag allowing only `'self'` (plus `ipc:` and
  `http://ipc.localhost` for Tauri IPC). `tauri.conf.json` defines a CSP as well.

### 8.2 IPC layer

- `ipc/bridge.ts` is the only module that imports `@tauri-apps/api`.
- `call(cmd, args)` checks `isTauri()` (presence of `window.__TAURI_INTERNALS__`), lazily imports
  `invoke`, and rejects with `CoreNotConnected` outside the desktop app.
- `core` contains one wrapper per command.
- The `on*` functions wrap `listen` and return an unsubscribe function.
- `ipc/types.ts` mirrors the Rust serialized types by hand; there is no code generation. When you
  change a Rust struct that crosses IPC, update this file.
- `ipc/transitions.ts` mirrors the session guards to enable or disable controls. The core
  re-checks every action.

### 8.3 State

`state/store.ts` (zustand, single store `useAppStore`):

| Field | Meaning |
|---|---|
| `section` | Active section id. Navigation is store-driven; there is no router. |
| `coreConnected` | `isTauri()` at load time. |
| `snapshot` | Latest `SessionSnapshot`. |
| `lastResult`, `recentResults` | Last `DictationResult` and up to `RECENT_RESULTS_MAX` (25) recent results, kept in memory only (timings are not stored on disk). |
| `cleanupBusy`, `runAiRewrite(historyId, transcript, action)` | Manual AI rewrite through `core.runCleanup`; updates `lastResult.editedText` and shows a toast. |
| `translationSource`, `lastTranslation`, `translationBusy`, `runTextTranslate(...)` | Translation page state. |
| `toasts`, `pushToast`, `dismissToast`, `toast(...)` | One toast at a time; auto-dismiss after 2.6 s (doubled for errors). |

`NAV_ITEMS` defines the sidebar. Every entry currently has `planned: false`, so the "Coming soon"
group in `Sidebar` renders nothing.

`state/useCore.ts`:

- `useCore(fn, deps)` returns `[CoreQuery<T>, reload]`, with states `loading`, `ok`,
  `disconnected` and `error`. `CoreNotConnected` maps to `disconnected`.
- `reload` re-runs the call.
- Results from an unmounted or stale effect are ignored.
- `Gate` renders the non-ok states.

`state/derive.ts`:

- `stateLabel`, `wordCount`, `todayStats`, `dayLabel`, `groupByDay`, `matchesQuery`, `fmtMs`;
- `wordsPerMinute` (null below 10 s of audio);
- `speedText`, `median`;
- `cpuAdvice`, which warns when a model of at least 1000 MB runs on CPU.

### 8.4 Shell and components

- `App.tsx`:
  - subscribes to `session_update`, `dictation_result`, `cleanup_result` and `translation_result`
    once, handling the React StrictMode double mount by unsubscribing late subscriptions;
  - renders `TitleBar`, `Sidebar`, the active section, and `Toasts`.
- `TitleBar`:
  - `data-tauri-drag-region` for dragging, double-click to maximize;
  - window buttons through `@tauri-apps/api/window` (allowed by `main-window.json`);
  - close calls `close()`, which the core turns into hide-to-tray when `close_to_tray` is on;
  - shows the live state label.
- `ShortcutRecorder`:
  - opens a dialog and calls `core.startShortcutCapture(role)`;
  - listens for `shortcut_capture` updates and also for DOM key events as a fallback. While the
    core recorder is active the hook swallows keys, so in practice updates come from the core;
  - on `done` (or a DOM-formatted shortcut) calls the provided `onSave`, which calls
    `update_settings`. The core enforces the shortcut rules there, and a refusal is shown in the
    dialog;
  - cancels the core capture on close and on unmount.
- `Select` is a custom listbox with keyboard support and an exported `typeAhead` helper. `Switch`
  is a styled checkbox (`role="switch"`). `Modal` is a dialog with optional Escape-to-close
  (disabled while recording a shortcut). `VoiceOrb` animates bars from the real level only while
  recording.

### 8.5 Sections

| Section (`SectionId`) | Component | Core calls |
|---|---|---|
| Home (`dashboard`) | `Dashboard` | `getSettings`, `listModels`, `getHistory`, `startDictation`, `stopDictation`, `cancelDictation`, `copyText`, `setHistoryEdit`, `runCleanup` (`light`, `concise`, `professional`), `cancelLlm`. In-window Enter starts or stops and Esc cancels (outside text inputs). |
| History (`history`) | `History` | `getHistory`, `exportHistory`, `clearHistory` (two-step confirm), `copyText`, `deleteHistoryEntry`. Search is client-side (`matchesQuery`). |
| Snippets (`snippets`) | `Snippets` | `listSnippets`, `upsertSnippet`, `deleteSnippet`, `copyText`. |
| Dictionary (`dictionary`) | `Dictionary` | `listDictionaryEntries`, `upsertDictionaryEntry`, `deleteDictionaryEntry`. |
| Translation (`translation`) | `Translation` | `getSettings`, `updateSettings`, `asrCapabilities`, `startTranslation`, `stopDictation`, `translateText`, `cancelLlm`, `copyText`. |
| Word Coach (`vocabulary`) | `Vocabulary` | `getSettings`, `updateSettings`, `vocabList`, `vocabDiscover`, `vocabSetStatus`, `vocabDeleteProfile`, `vocabDictionaries`, `vocabReport`. |
| Stats (`stats`) | `Stats` | `listModels` (measured speeds); timings come from `recentResults`. |
| Models (`models`) | `ModelManager` | `listModels`, `asrCapabilities`, `getModelDir`, `getSettings`, `selectModel`, `verifyModel`, `removeModel`, `downloadModel` (after a consent dialog showing size, license and source URL), `cancelModelDownload`, `benchmarkModels`, `openModelFolder`. |
| Settings (`settings`) | `Settings` | `getSettings`, `updateSettings`, `listInputDevices` (reloaded on `audio_devices_changed`, window focus, and `navigator.mediaDevices` `devicechange`), `llmHealth`. |
| Assistant & MCP (`assistant`) | `Assistant` | `getSettings`, `updateSettings`, `runAssistant` (including approve-once), `startAssistantVoice`, `stopDictation`, `cancelLlm`, `validateApprovedPath`, `pickApprovedPaths`, `listAuditLog`, `mcpStatus`, `mcpStartHttp`, `mcpStopHttp`, `mcpRegenerateToken`, `copyText`. |

The Assistant page's "Deny" button only clears the pending approval locally; no core call is
made, and the issued token simply expires.

### 8.6 Overlay window

`overlay/Overlay.tsx` subscribes to `session_update` and renders a pill with nine bars
(`BAR_COUNT`). The bars are a scrolling history of the real level (`nextBars`), updated every
60 ms. The label comes from `overlayLabel`. The window is non-focusable and click-through (set by
the core), so it never steals the caret from the target app.

### 8.7 Styling

All main-window styles are in `src/styles/theme.css` (design tokens as CSS custom properties plus
component classes); the overlay uses `overlay/overlay.css`. The palette and typography rationale
is recorded in `docs/ui-direction.md`. Some components use inline `style` props for one-off
layout; the CSP allows inline styles (`'unsafe-inline'` in `style-src`).

---

## 9. Security model as implemented

This section describes what the code enforces today. `docs/01-security.md` is the normative
policy; differences are called out.

### 9.1 Renderer isolation

- The renderer has no Node or filesystem access. Capabilities grant only `core:default` plus five
  window-control permissions to the main window. No Tauri plugins (fs, shell, http,
  global-shortcut) are exposed to JavaScript.
- Both HTML entries and `tauri.conf.json` set a CSP limited to `'self'`. Scripts from other origins
  and inline scripts are blocked; inline styles are allowed.
- Every OS capability is a command in `commands.rs`. Commands validate their inputs; for example,
  `update_settings` rejects unknown keys and invalid shortcuts, `download_model` accepts only
  catalog ids, and model ids for user files are checked against path traversal.

### 9.2 Data at rest

- Raw transcripts are immutable at the database level (trigger) and in code (`set_edit` and
  `cleanup_history_entry` write only `edited_text`).
- History storage can be turned off (`store_transcripts`). Voice translations and AI rewrites stay
  out of history unless enabled.
- `clear_history` and `delete_vocab_profile` run `VACUUM` so deleted text does not linger in free
  pages.
- Recordings are never written to disk.
- The policy audit log stores the SHA-256 of tool arguments, not the arguments themselves.
- If the database cannot be opened, the app runs on an in-memory database and reports
  `persistent: false` through `storage_info` (no UI currently displays it).

### 9.3 Network

- **Model download** is the only remote egress implemented. It requires an explicit consent flag
  from the UI, accepts only catalog ids, accepts only https URLs on `MODEL_DOWNLOAD_HOSTS`, caps the
  size, and verifies the pinned SHA-256 before the file is renamed into place.
- **LLM endpoints** must be loopback (`127.0.0.1`, `localhost`, `::1`); `validate_endpoint` refuses
  anything else. The client is built with `no_proxy` and with redirects disabled, so a local
  server cannot forward the transcript elsewhere.
- **The MCP HTTP server** binds `127.0.0.1` only.
- **Offline mode is not wired.** `Settings::offline_mode` defaults to true, but no runtime code
  reads it. `commands::download_model` passes a hard-coded `false` as the offline argument to
  `download_file_verified`, so the consent flag is the only gate on downloads. The LLM guard passes
  `false` too, but that path is loopback-only regardless. There is no UI control for offline mode.
  `docs/feature-status.md` and `docs/decisions.md` record the download behavior as a known,
  deliberate choice (consent is the opt-in).
- **Download redirects are not re-validated.** WinHTTP follows redirects itself (the code says so
  in `stream_https_to_file`), and redirect targets are not passed back through `guard_url`; only
  the final status is checked. The allowlist includes a Hugging Face storage host, which suggests
  redirects are expected. The SHA-256 check still protects integrity.
- **No telemetry.** No code sends telemetry, and no analytics libraries are present.

### 9.4 LLM use

- Cleanup, translation, and Word Coach examples call `LlmProvider::complete` with a system and a
  user message only. The trait has no tool interface, so these calls cannot use tools.
- Transcripts are wrapped in tags (`<transcript>`) and treated as content.
- Replies are capped (4096 tokens requested, 64 KB accepted, 360 s total). Truncated or
  unfinished replies are rejected rather than inserted.
- `<think>` blocks are stripped from replies.
- AI output never replaces the raw transcript.

### 9.5 Tool use (assistant and MCP)

- All tool calls go through `PolicyEngine::authorize`, which logs every decision.
- Only seven read tools and one write tool are known; anything else is denied. There are no
  destructive or external tools.
- **In-app assistant** (`run_assistant_turn`):
  - at most 5 tool calls per turn, with output capped at 32 KB;
  - untrusted content is wrapped (`<untrusted_context>`, `<untrusted_tool_result>`);
  - the write tool returns `NeedsApproval`, and the UI shows the rendered arguments with an
    "Approve once" button;
  - approval tokens are single-use, bound to the tool and argument hash, and expire after 120 s.
- **MCP** (stdio and HTTP):
  - only six tools are exposed (no file tools) and `approved_folders` is empty;
  - the write tool runs only when `mcp_allow_writes` is set (or the stdio server is started with
    `--mcp-allow-writes`). In that case it runs without an in-app approval prompt; otherwise it is
    refused as "writes disabled";
  - `docs/01-security.md` says write tools require in-app approval, so this is a deliberate
    setting-level opt-in that differs from the per-call rule.
- **File access** (`read_approved_file`):
  - only inside `approved_folders`, via `resolve_approved_path`;
  - device paths, relative paths, alternate data streams and traversal are rejected;
  - containment is checked lexically before any filesystem access, so UNC paths cannot trigger
    network I/O;
  - the target must be a regular file outside the forbidden roots and not matching the forbidden
    patterns;
  - refusals use a shared message, so missing and outside files look the same;
  - size and decompression caps apply.

  The forbidden-pattern check is a substring match, so it is broader than intended in some cases
  (for example, any path containing `.env` is refused, including `.environment`).

### 9.6 HTTP MCP server

Covered in section 5.16:

- loopback bind;
- Host and Origin validation (DNS-rebinding and browser cross-origin protection);
- a bearer token compared in constant time;
- POST only;
- a 64 KB body limit, header line and count limits, and a 15 s connection timeout. The token is stored in `kv_meta` and shown to the user, who can reveal, copy and rotate
it.

### 9.7 Text insertion

- Text is sanitized of control characters, and every line-break form is normalized to `\n`.
- Insertion never goes to password fields, Voxelle's own window, or elevated windows from a
  non-elevated process.
- Multi-line text is never typed into terminals.
- Pastes use the clipboard-history exclusion formats and restore the user's clipboard when
  unchanged.
- The outcome reports `copied-only` honestly when insertion was not attempted.

### 9.8 Models

- Catalog models are verified by SHA-256 before their first load, and again whenever the file
  stamp changes.
- User-added files have no checksum. They are format-checked on every load and cannot be
  "verified" in the UI.

---

## 10. Testing

### 10.1 Rust

Unit tests live in `#[cfg(test)]` modules inside each source file. At the time of writing there
are about 148 `#[test]` functions in `src-tauri/src` plus 4 in `src-tauri/tests/asr_model.rs`.
Counts change frequently; use `cargo test -- --list` for the current number. The table
summarizes each module's tests by area; read the test modules for exact coverage.

| Area | What is tested |
|---|---|
| `session::state`, `session` | Every allowed and refused transition; generation increments; volatile fields reset. |
| `audio` | Downmix, level mapping, peak frame dBFS, resampler accuracy and lengths. |
| `asr`, `asr::whisper`, `asr::wer` | Segment joining and annotation removal, language-code validation, thread count, WER math. |
| `postprocess` | Fillers, punctuation and capitalization options, dictionary matching rules, snippet exact and inline expansion. |
| `insert` | `sanitize_for_insertion` (including lone carriage returns), `choose_strategy` for every target kind; Windows window-class classification. Two real-clipboard tests in `insert/windows.rs` are `#[ignore]`d (run with `cargo test -- --ignored` on a desktop session). |
| `hotkeys`, `hotkeys::capture` | Parsing and formatting, shortcut rules (including layout chords), duplicates, repair, matcher behavior (combos, modifier-only push-to-talk, chords, Win masking, Cancel only while active), recorder outcomes. |
| `hotkeys::windows` | `test_hook_install_and_reinstall` installs a real low-level hook; it is not ignored, so `cargo test` on Windows touches the real keyboard hook briefly. |
| `models` | Catalog integrity, user file-name rules, GGML header inspection, verification, recommendation. |
| `net` | Offline blocking, allowlist, loopback allowance, https requirement. |
| `storage::db` | Migrations, raw-transcript immutability trigger, history CRUD and retention, vocab suggestion replacement and profile deletion, snippets and dictionary uniqueness. |
| `llm` | Endpoint validation (loopback only), `<think>` stripping, action parsing. |
| `translate` | Whisper-translate eligibility and readiness errors. |
| `vocab` | Report statistics, lexicon lookups, discovery ranking and batching, register filtering, LLM example validation. |
| `policy` | Approval token handling and approved-path resolution against traversal and forbidden paths. |
| `assistant` (`red_team_tests`) | Prompt-injection canary in untrusted context, refusal of self-approval, "latest transcript" lookup, docx/pdf text extraction. |
| `mcp` | Host and Origin validation, bearer token, header line and count caps, JSON-RPC handling, tool allowlist. |

`tests/asr_model.rs` (requires `VOXELLE_TEST_MODEL` and corpus audio):

- `transcribes_a_corpus_clip_accurately`: WER of at most 0.15 on clip `s01`, with language `en`.
- `quiet_noise_is_gated_before_asr`: synthetic room noise is below the speech gate. This part
  always runs; with a model it also logs what whisper would have produced.
- `cancel_stops_transcription_promptly`: a cancel at 30 ms returns `Cancelled`, and the backend is
  usable afterwards.
- `pre_cancelled_token_returns_immediately`: a pre-cancelled token returns `Cancelled` in under
  50 ms.

### 10.2 Frontend

Vitest with jsdom and globals; test files match `src/**/*.test.{ts,tsx}`. There are 32 test cases
in five files:

| File | Covers |
|---|---|
| `ipc/transitions.test.ts` | Guard functions over all states. |
| `state/derive.test.ts` | Labels, today stats, day grouping, search, formatting, WPM, speed text, median, CPU advice. |
| `components/shortcutUtils.test.ts` | DOM code mapping, reserved keys, modifier-only shortcuts, canonical order, multi-key refusal. |
| `components/Select.test.ts` | `typeAhead` wrapping and matching. |
| `overlay/bars.test.ts` | `nextBars` shifting and clamping, `overlayLabel`. |

No component rendering tests exist.

### 10.3 Manual and measurement tests

- `docs/manual-tests.md` lists the manual steps, including real-voice dictation into other apps
  with networking disabled, which automated tests cannot cover.
- `scripts/insert-probe.ps1` measures insertion success against a harness-owned window.
- `scripts/bench-asr.ps1` and the `asr_bench` example measure speed and accuracy over the
  corpus.
- `play_to_device` with a virtual audio cable can drive the full dictation loop without speaking.

---

## 11. Extending Voxelle

### 11.1 Adding a command

1. Write the function in `src-tauri/src/commands.rs` with `#[tauri::command]`. Take
   `State<AppState>` or `AppHandle` as needed, and return `Result<T, String>` with a serializable
   `T` (`#[serde(rename_all = "camelCase")]` for structs).
2. If it can block (I/O, the `asr` lock, network, hashing), make it `async` and wrap the body in
   `blocking(move || { ... })`. Use `app.state::<AppState>()` inside the closure. Keep sync
   commands to short in-memory or small database operations, because they run on the main
   thread.
3. Follow the lock-order rules in section 3.4.
4. Register it in the `generate_handler!` list in `lib.rs`.
5. Add the TypeScript type to `src/ipc/types.ts` and a wrapper to `core` in `src/ipc/bridge.ts`.
   Argument keys are the camelCase form of the Rust parameter names.
6. Add Rust unit tests for any logic you put in a module (keep the command thin), and update
   `docs/feature-status.md`.

No capability change is needed for app commands; capabilities control Tauri core and plugin
permissions, not custom commands.

### 11.2 Adding a setting

1. Add the field to `Settings` in `src-tauri/src/storage/mod.rs` and its value in
   `impl Default for Settings`. `#[serde(default)]` lets existing database rows load without a
   migration.
2. Mirror it in `Settings` in `src/ipc/types.ts`.
3. Read it where needed. Prefer copying it out of `state.settings` and dropping the guard before
   doing work.
4. If changing it must have a live effect (as with hotkeys, keep-mic, MCP writes, or model
   preload), add that to `commands::update_settings` after `save_settings`.
5. Add a UI control that calls `core.updateSettings({ field })`.

### 11.3 Adding a catalog model

1. Add a `CatalogEntry` to `models::CATALOG` with the exact `file_name` under `MODEL_SOURCE_BASE`,
   the exact `size_bytes`, the SHA-256, `multilingual`, and an estimated `memory_mb`. Compute the
   size and hash from the downloaded file yourself; do not copy them from an untrusted listing.
2. Add a reference latency to `models::reference_p50_ms` so `recommend` can rank it.
3. If it is hosted elsewhere, the host must be added to `net::MODEL_DOWNLOAD_HOSTS` and
   `MODEL_SOURCE_BASE` must change. Treat that as a security-relevant change.
4. Check that the model license is compatible and record it in `docs/dependencies.md`.
5. Run the `models` tests and download the model once through the app to confirm the size and
   hash match.

Users can also drop any whisper.cpp `.bin` file into the model folder; it appears with a `file:`
id without code changes.

### 11.4 Adding a policy tool (assistant)

1. Classify it in `PolicyEngine::tool_risk`. Unknown names are denied by default. Use `Write`
   for anything that changes stored data; `Destructive` and `External` have no implemented
   execution path and would need UI and policy work first.
2. Implement it in `assistant::execute_tool`. Validate and bound every argument (limits, ids,
   lengths), return plain text, and let `cap_output` cap it. For file access, always go through
   `policy::resolve_approved_path`.
3. Describe it in the system prompt string built in `assistant::run_assistant_turn`, which lists
   the available tools and their argument shapes for the model. (At the time of writing that
   list omits `get_word_details`, so the model is not told about that tool.)
4. Add a red-team test in `assistant::red_team_tests` (for example, injected instructions in
   tool output must not trigger it, and it must not run with a forged token).

### 11.5 Exposing a tool over MCP

1. The tool must already be a policy tool (section 11.4).
2. Add its name to `mcp::EXPOSED_MCP_TOOLS` and its JSON schema to the `tools/list` response in
   `mcp`.
3. MCP runs tools with an empty `approved_folders`, so file tools cannot read anything over MCP
   even if exposed. Keep it that way unless the security doc is updated.
4. Write tools are governed by `mcp_allow_writes` (section 9.5). Document the tool in
   `docs/mcp-setup.md`.

### 11.6 Adding a UI section

1. Add an id to `SectionId` and an entry to `NAV_ITEMS` in `src/state/store.ts`. Set
   `planned: true` if the feature is not implemented; the sidebar then lists it under "Coming
   soon", and `sections/Planned.tsx` can be rendered as its page.
2. Add an icon to `ICONS` in `components/Sidebar.tsx` (and to `components/Icons.tsx` if needed).
3. Create `src/sections/<Name>.tsx`. Load data with `useCore` and render it through `Gate` so the
   disconnected and error states are honest. Report results with `toast`.
4. Render it in `App.tsx` under `section === "<id>"`.
5. Use existing classes from `theme.css` and the palette in `docs/ui-direction.md`.

---

## 12. Known limitations and platform status

### 12.1 Platform status

| Capability | Windows | macOS / Linux |
|---|---|---|
| Microphone capture (cpal) | Implemented | Should compile and run through cpal; not verified on these platforms |
| Device hot-plug notifications | Implemented (`IMMNotificationClient`) | No hot-plug watcher; device list refreshes on window focus or Rescan |
| Speech recognition (whisper.cpp, CPU) | Implemented | Expected to work; not verified |
| Vulkan GPU | Implemented (`gpu-vulkan`) | Feature is not platform-gated; not verified |
| Global shortcuts | Implemented (low-level hook) | `hotkeys::start` returns an error; shortcuts unavailable |
| Shortcut recorder | Implemented | Returns an error |
| Text insertion | Implemented (typing, paste, copy) | `UnsupportedInserter` (always fails) |
| Clipboard copy (`copy_text`) | Implemented | Returns an error |
| Model download | Implemented (WinHTTP) | Returns an error; manual copy into the model folder works |
| Native file picker for approved paths | Implemented | Returns an error; typed paths work |
| Open folder | `explorer` | `open` (macOS) / `xdg-open` (Linux) |
| Tray, overlay, single instance, MCP | Implemented through Tauri and portable Rust | Expected to work; not verified |

### 12.2 Known limitations and inconsistencies in the code

1. **The offline mode setting has no effect.** It is never read, it has no UI, and
   `download_model` hard-codes the offline argument to `false` (section 9.3).
2. **The `cleanup_result` event is never emitted.** The frontend subscribes to it in `App.tsx`,
   but no Rust code emits it. Automatic cleanup results arrive inside `dictation_result` instead.
3. **The dictionary folder is unused.** `Lexicon::load` ignores its directory argument, so files
   placed in `<model_dir>/dictionaries` (the folder `open_dictionary_folder` opens) are not
   loaded. No UI calls `openDictionaryFolder` at the moment.
4. **Several bridge wrappers have no caller.** `insertAssistantText`, `storageInfo` and
   `getSessionSnapshot` are wired but unused, so assistant answers can be copied but not
   inserted, and a non-persistent database is not shown to the user.
5. **The UI and core disagree on some values.**
   - The UI's `aiCleanupMode` type lists `off`, `light` and `full`, while the core also accepts
     `cleanup`, `concise`, `professional` and `casual`.
   - The UI's `vocabRegister` options include `academic` and `historical`, which the discovery
     code may not treat specially (section 5.13).
6. **No UI exists for retention or the model directory.** `retention_days` and `model_dir` work in
   the core but can only be changed by editing settings.
7. **Sync commands run on the main thread.** Most are short, but `update_settings` and
   `select_model` write to SQLite, and `mcp_start_http` binds a socket and joins a previous server
   thread. A slow disk or a busy database connection can briefly stall the UI.
8. **The mic opens while the session lock is held.** `start_mode` holds `session` while the
   microphone opens. That can take up to the device timeout on a misbehaving device, and during
   that time anything that needs `session` waits (including `get_session_snapshot` and the
   Cancel hotkey's `dictation::cancel`).
9. **Benchmarking blocks dictation.** `benchmark_models` holds `asr` for every installed model
   in turn, and a dictation stopped meanwhile waits for it to finish.
10. **Download redirects are not re-validated** (section 9.3).
11. **The forbidden-path check is a substring match** and can over-block (section 9.5).
12. **Streaming transcription is not implemented.** `Capabilities::streaming` is always false;
    transcription starts after stop.
13. **The Assistant only receives voice prompts while its page is open.** If the user is on
    another section when an assistant voice prompt finishes, the main window is shown but the
    prompt is not run (inferred from the code; see section 6.3).
14. **No end-to-end test covers a real voice.** The P0 definition of done still needs the manual
    run in `docs/manual-tests.md` (hotkey, speak, insert into another app, with networking
    disabled).

### 12.3 Where this guide and other documents disagree

These statements in other documents do not match the code at the time of writing.

**`docs/architecture.md`**

- It says `VOXELLE_DATA_DIR` overrides the database location. Only the MCP stdio mode reads it
  (`mcp::resolve_default_db_path`); the app itself always uses Tauri's app data directory.
- It lists `cleanup_result` among the events. No Rust code emits it (section 12.2).
- It says entering any terminal state releases the microphone. With keep-mic-ready on, the
  stream stays open after a completed dictation for the configured time (`keep_mic_ready_secs`,
  section 7).
- It calls the model folder user-selectable. `model_dir` exists in settings, but there is no UI
  to change it (section 12.2).
- It says all network egress goes through `net/`. The LLM client uses `net::guard_url` for the
  check but makes its own `reqwest` requests in `llm`.

**`docs/feature-status.md`**

- It describes a small seed dictionary plus a loader for `<model_dir>/dictionaries/*.{json,tsv}`.
  The code embeds a ~22k-entry lexicon and ignores that folder.
- It lists a CUDA build (`gpu-cuda`). There is no such Cargo feature.
- Some test counts are out of date (for example, `vocab` now has 13 tests).

**`README.md`**

- It says the speech models range from tiny to large-v3-turbo. The built-in catalog starts at
  base; a tiny model works only as a user-supplied `.bin`.
- It lists retention limits under History. Retention works in the core, but there is no UI
  control for it.

