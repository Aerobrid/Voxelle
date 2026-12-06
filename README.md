# Voxelle

Local, private-first dictation and voice AI for the desktop. Press a shortcut, speak, and Voxelle
types what you said into whatever app has the cursor. Speech recognition runs on your own CPU or
GPU. There is no account, no subscription, no cloud transcription and no telemetry. Your audio and
transcripts stay on your machine.

> **Status: pre-release (0.0.1).** Every feature below is built and covered by automated tests.
> Several still need a person to try them end to end on real hardware before they are called
> finished. [`docs/feature-status.md`](docs/feature-status.md) lists every feature with the evidence
> behind it. Features that do not exist yet are labeled *planned* in the app; nothing is faked.
> Windows is the primary platform today. On Linux and macOS, text insertion, global shortcuts,
> clipboard copy and in-app model downloads are not implemented yet. The app reports this
> instead of pretending (see [`docs/platform-notes.md`](docs/platform-notes.md)).

## What it does

| Area | What you get |
|---|---|
| **Dictation** | Global shortcuts for toggle, push-to-talk, cancel, translate and assistant. A small always-on-top indicator that never steals focus. Text is inserted at the cursor by typing, by pasting (your clipboard is restored afterward), or, if neither is safe, by copying it with an explanation of why. |
| **Speech models** | whisper.cpp models from Base to Large v3 Turbo in the built-in catalog; any other whisper.cpp `.bin` (e.g. Tiny) works as your own file. Optional GPU (Vulkan) with automatic CPU fallback. Consented in-app downloads checked against pinned SHA-256 hashes. Per-machine benchmark and recommendation. Your own `.bin` files are supported too. |
| **Clean-up** | Deterministic punctuation, capitalization and filler-word removal. Optional rewriting with a **local** LLM (Ollama or any OpenAI-compatible server on your machine): *Clean up*, *Concise*, *Professional*. The raw transcript is always kept, unchanged. |
| **Dictionary & snippets** | Teach it names and jargon (they also guide recognition). Say a trigger phrase to insert saved text. |
| **Translation** | Speak in one language and insert another, using Whisper's built-in translate-to-English or your local LLM. |
| **Word Coach** | Suggests better words based on how you actually speak, with a speech report (fillers, vague words, variety). |
| **Assistant & MCP** | A voice assistant whose tools run only through a deny-by-default policy engine with per-call approval, plus a local MCP server (stdio, or loopback HTTP with a token) so other local AI tools can search your transcripts. |
| **History & stats** | Search, edit, copy, export or delete dictations, or turn history off. Timing and speed stats. |

## Privacy model in one paragraph

The dictation path (microphone → Whisper → clean-up → insertion) never touches the network. All
network destinations are approved by one module (`src-tauri/src/net`). It allows only model
downloads from Hugging Face after you consent in the app, plus loopback (`127.0.0.1`/`localhost`)
calls to your own LLM server. AI output never replaces the raw transcript. Clean-up, translation and Word Coach
LLM calls get no tools. Assistant tools go through the policy engine described in
[`docs/01-security.md`](docs/01-security.md).

## Install

Pre-built installers are not published yet. Build from source (below), or run
`scripts\win-env.cmd npm run tauri build` to produce an installer under
`<target dir>\release\bundle\` (see the next section for where the target directory is).

After first launch, open **Models**, download a model (or drop a whisper.cpp `.bin` into the model
folder), then press the toggle shortcut shown on **Home** in any app.

## Build from source

Requirements (Windows):
- Node 20+
- Rust stable with the `x86_64-pc-windows-msvc` toolchain
- Visual Studio Build Tools with the C++ workload, plus Ninja and LLVM/Clang (needed to build whisper.cpp)
- For GPU builds: the LunarG Vulkan SDK

`scripts\win-env.cmd` finds MSVC, Ninja and LLVM and puts the Cargo target directory on a short
path without spaces, which the whisper.cpp build needs. It uses `%USERPROFILE%\.voxelle-target`,
falling back to `%PUBLIC%\.voxelle-target` or `C:\vxt` when that path contains a space, unless
`CARGO_TARGET_DIR` is already set. Run Rust commands through it.

```bash
npm install

# Tests
npm test                                                                    # UI unit tests (Vitest)
npm run build                                                               # type-check + production UI build
scripts\win-env.cmd cargo test --manifest-path src-tauri\Cargo.toml --lib   # Rust core unit tests

# Run the desktop app (CPU build)
scripts\win-env.cmd npm run tauri dev

# GPU (Vulkan) build
scripts\win-env.cmd npm run tauri dev -- --features gpu-vulkan

# Installer
scripts\win-env.cmd npm run tauri build
```

`src-tauri/tests/asr_model.rs` is an integration test that needs a downloaded model and is ignored
by default. `scripts/bench-asr.ps1` and `scripts/insert-probe.ps1` are the speed and insertion
benchmarks used for the numbers in `docs/feature-status.md`.

## Repository layout

```
src/                    React + TypeScript UI (one window plus the overlay window)
  App.tsx, main.tsx     app shell, global event subscriptions
  sections/             one file per page (Dashboard = Home, History, Settings, Models, …)
  components/           shared controls (Select, Switch, Modal, ShortcutRecorder, TitleBar, …)
  ipc/                  bridge.ts (every IPC call + event), types.ts (mirrors Rust structs)
  state/                zustand store, derive.ts (pure UI logic, unit-tested), useCore hook
  overlay/              the recording indicator window
  styles/theme.css      the whole design system (tokens + components)
src-tauri/src/          Rust core
  lib.rs                Tauri setup, plugin wiring, IPC command registration
  commands.rs           every #[tauri::command] the UI can call
  dictation.rs          the dictation pipeline: record → transcribe → clean up → insert → store
  app_state.rs          shared state (mutexes, settings, model facts) and its lock order
  session/              dictation state machine
  audio/                microphone capture (cpal, WASAPI device notifications)
  asr/                  SpeechBackend trait + whisper.cpp backend
  hotkeys/              low-level keyboard hook, shortcut matcher, shortcut recorder
  insert/               text insertion strategy + Windows adapter (SendInput, clipboard, UIA)
  models/               model catalog, verification, user models, recommendation
  postprocess.rs        punctuation / capitalization / fillers, dictionary, snippets
  llm/                  local LLM client (Ollama + OpenAI-compatible), clean-up prompts
  translate/            dictation translation
  vocab/                Word Coach analysis and suggestions
  assistant/ policy/    voice assistant and its deny-by-default tool policy engine
  mcp/                  MCP server (stdio + loopback HTTP)
  net/                  the single network egress module
  storage/              SQLite schema, migrations, queries
docs/                   design, security, status and developer documentation
scripts/                Windows build environment, benchmarks, icon generation
assets/branding/        logo sources (icons are derived from these)
```

## Documentation

| Document | Read it for |
|---|---|
| [`docs/developer-guide.md`](docs/developer-guide.md) | In-depth walkthrough of the codebase: every module and its main functions, IPC commands and events, threads and locks, the database, and how to extend things. |
| [`docs/architecture.md`](docs/architecture.md) | The big picture: processes, threads, module boundaries, the state machine. |
| [`docs/01-security.md`](docs/01-security.md) | Threat model and the rules every change must follow. |
| [`docs/feature-status.md`](docs/feature-status.md) | What works, what is experimental, and the evidence for each. |
| [`docs/decisions.md`](docs/decisions.md) | Why things are the way they are (dated decision log). |
| [`docs/ui-direction.md`](docs/ui-direction.md) | Palette, typography and design rules. |
| [`docs/mcp-setup.md`](docs/mcp-setup.md) | Connecting MCP clients. |
| [`docs/manual-tests.md`](docs/manual-tests.md) | Hands-on checks that can't be automated. |
| [`docs/dependencies.md`](docs/dependencies.md) | Every dependency with its justification and license. |

## License

Apache-2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
