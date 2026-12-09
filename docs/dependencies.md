# Dependencies & licenses

Every dependency needs a one-line justification + license check before use (CLAUDE.md). Permissive
or compatible licenses only (MIT / Apache-2.0 / BSD / ISC / MPL-2.0 / Unlicense / SIL-OFL for fonts).
No GPL/AGPL in shipped code. Models get their own license check before bundling or download.

Status legend: **planned** = intended, not yet added to a manifest · **added** = in a lockfile ·
**verified** = license confirmed from the package's own manifest/LICENSE file.

## Build toolchain (developer machine, not shipped)
| Tool | Version | License | Why |
|---|---|---|---|
| Node / npm | 24.11.1 / 11.6.2 | — | Frontend build/test (Vite). verified present |
| Rust/cargo | 1.96.0 (msvc) | — | Core build. verified present |
| Visual Studio C++ tools (VS 18) | MSVC 14.51 | proprietary (build tool only) | Rust MSVC linker + whisper.cpp C/C++ compile. verified present 2026-10-14 |
| CMake | 4.2.1 | BSD-3 | Builds whisper.cpp. verified present |
| Ninja (bundled with VS) | — | Apache-2.0 | CMake generator; avoids the cmake-crate /O2 bug and MAX_PATH (see decisions 2026-10-14) |
| LLVM / libclang | 23.1.7 | Apache-2.0 WITH LLVM-exception | bindgen for whisper-rs-sys (bundled bindings are Linux-only). Installed 2026-10-14 via winget; reinstalled 2026-12-08 (23.1.7) after removal |
| LunarG Vulkan SDK | 1.4.363.0 | Apache-2.0 (components per SDK `Licenses/`) | Headers + `glslc` to build whisper.cpp's Vulkan backend. Installed 2026-10-14 via winget. Not shipped |
| WebView2 Runtime | 154.x | Microsoft (system component) | Tauri renderer on Windows. verified present |

## Rust crates
| Crate | Version | Purpose (one line) | License | Status |
|---|---|---|---|---|
| tauri | 2.12 | Desktop shell, IPC, windows (main + overlay); features `tray-icon`, `image-png` for the tray (2026-10-15) | MIT OR Apache-2.0 | added |
| tauri-plugin-single-instance | 2.5.4 | A second launch focuses the running app instead of starting a second keyboard hook/tray (2026-10-15) | Apache-2.0 OR MIT (verified `LICENSE.spdx`, both license files present) | added, verified 2026-10-15 |
| serde / serde_json | 1 | IPC + settings serialization | MIT OR Apache-2.0 | added |
| thiserror | 1 | Error types across modules | MIT OR Apache-2.0 | added |
| chrono | 0.4 | History timestamps (RFC 3339); default features off | MIT OR Apache-2.0 | added |
| cpal | 0.18.2 | Cross-platform microphone capture | Apache-2.0 | added, verified 2026-10-14 |
| whisper-rs | 0.16.0 | Rust bindings to whisper.cpp (local ASR). Feature `raw-api` (2026-12-08) only re-exports whisper-rs-sys, already a dependency, for GPU device enumeration; no new crates | Unlicense | added, verified 2026-10-14 |
| whisper-rs-sys (bundles whisper.cpp + ggml) | 0.15.0 | Builds/links whisper.cpp | Unlicense; whisper.cpp/ggml MIT | added, verified (whisper.cpp `LICENSE` = MIT) |
| sha2 | 0.11.1 | SHA-256 model integrity verification | MIT OR Apache-2.0 | added, verified |
| windows / windows-core (Windows only) | 0.62.2 | Core Audio `IMMNotificationClient` hotplug (`Win32_Media_Audio`), consented HTTPS model download (`Win32_Networking_WinHttp`), UI Automation password/paste check (`Win32_UI_Accessibility`, `Win32_System_Variant`) | MIT OR Apache-2.0 | added, already in `Cargo.lock` |
| windows-sys (Windows only) | 0.61.2 | SendInput, clipboard, LL keyboard hook, token elevation | MIT OR Apache-2.0 | added, verified; already in tree via Tauri (no new code compiled) |
| reqwest | 0.13 (default-features off, `json`) | Local/loopback HTTP calls to Ollama / OpenAI-compatible endpoints | MIT OR Apache-2.0 | added, already in `Cargo.lock` via Tauri |
| tokio | 1 (`rt`, `rt-multi-thread`, `net`, `io-util`, `time`, `sync`) | Async HTTP client runtime + loopback MCP HTTP server (`127.0.0.1` only) | MIT | added, already in `Cargo.lock` via Tauri |
| url | 2 | Strict scheme/host parsing in `net::guard_url` and MCP Origin validation | MIT OR Apache-2.0 | added, already in `Cargo.lock` via Tauri |
| flate2 | 1.1 | Bounded DEFLATE/zlib decompression for `.docx` / `.pdf` reading in assistant | MIT OR Apache-2.0 | added, already in `Cargo.lock` via Tauri |
| hound (dev-dependency) | 3.5.1 | Read WAV corpus in the ASR benchmark tool only | Apache-2.0 | added (dev only, not shipped) |
| rusqlite (feature `bundled`, builds libsqlite3-sys) | 0.40.2 | SQLite storage: settings, history, model facts; migrations; parameterized queries | MIT (rusqlite, libsqlite3-sys); SQLite itself public domain | added, verified 2026-10-14 |

Rejected/not used: `rdev`, `enigo`, `arboard`, `tauri-plugin-global-shortcut` — the Windows
adapters are ~400 lines over `windows-sys`, which was already a transitive dependency; this gives
key-up detection, injected-event filtering, and full clipboard save/restore that the candidates do
not all provide. Revisit for macOS/Linux adapters.

**Vulkan at runtime:** the `gpu-vulkan` build links `vulkan-1.dll` (the Khronos loader, Apache-2.0)
which ships with GPU drivers; we do not redistribute it. Shaders are compiled at build time by
`glslc`; no SDK component is shipped.

## Frontend packages (planned for P0)
| Package | Purpose | License | Status |
|---|---|---|---|
| react / react-dom | UI | MIT | planned |
| typescript | Types | Apache-2.0 | planned |
| vite + @vitejs/plugin-react | Build/dev server | MIT | planned |
| @tauri-apps/api | Renderer↔core IPC (no direct OS access) | MIT/Apache-2.0 | planned |
| vitest | Frontend unit tests | MIT | planned |
| zustand *(candidate)* | Small state store for session/state-machine mirror | MIT | planned |

## Fonts
| Font | Use | License | Status |
|---|---|---|---|
| Inter (npm `@fontsource-variable/inter` 5.3.0) | UI text: one readable look on every OS (user asked for a nicer font, 2026-10-17) | SIL OFL 1.1 (verified package `LICENSE`; package manifest `OFL-1.1`) | added, verified 2026-10-17 — bundled by Vite into the app, nothing fetched at runtime |
| JetBrains Mono (npm `@fontsource-variable/jetbrains-mono` 5.3.0) | Shortcut keys, numbers, file paths | SIL OFL 1.1 (verified package `LICENSE`) | added, verified 2026-10-17 — bundled, nothing fetched |

Fonts are bundled locally, never fetched from a CDN at runtime (offline-by-default; no network in the
core loop).

## Bundled data
| Data | Use | License | Status |
|---|---|---|---|
| WordNet 3.0 (Princeton University), derived into `src-tauri/src/vocab/builtin_lexicon.tsv.gz` | Word Coach definitions, examples, parts of speech (offline thesaurus) | WordNet 3.0 license: permissive (use, copy, modify, distribute, commercial OK); copyright notice + disclaimer must accompany all copies; no use of Princeton's name in advertising | compatible with Apache-2.0. License verified 2026-12-06 from wordnet.princeton.edu; full text in `NOTICE`, which must ship with builds |
| wordfreq 3.1.1 subset, `src-tauri/src/vocab/uncommon-en.txt` | Rarity index for the "advanced" Word Coach style | CC BY-SA 4.0 (derived data) | attribution in `NOTICE`; share-alike applies to this data file only, not the app code |

## Models (never committed; downloaded only with consent + checksum)
| Model | Purpose | License | Status |
|---|---|---|---|
| whisper.cpp GGML `.bin` (base, base.en, small, small.en, medium, large-v3-turbo; Q5 quantized) | Local ASR | MIT (OpenAI Whisper weights, MIT; GGML conversions in the whisper.cpp model repo, MIT) | catalog with pinned SHA-256 in `src-tauri/src/models/mod.rs`; base/small/medium/large-v3-turbo downloaded for benchmarking 2026-10-14, all four hashes matched |

## Known advisories (tracked)
- `npm audit` (2026-10-13) reports 6 advisories (2 critical, 1 high, 3 moderate) — **all in the
  dev/test toolchain** (`vitest`, `@vitest/mocker`, `vite`, `vite-node`, `esbuild`, `tinypool`).
  They affect the local dev server and test runner, not the shipped app bundle. Fixing requires
  major bumps (vite 7 / vitest 3). Deferred to the CI/audit slice; not shipped, so not blocking.
  A production `npm audit --omit=dev` is the gate before release.

## Tools we deliberately avoid shipping
- No pickle / remote-code model formats (security.md §6) — GGUF/safetensors/ONNX only.
- No telemetry/analytics/crash SDKs (PostHog, Sentry, etc.) — forbidden by non-negotiables.
- No cloud ASR/LLM SDKs in the core loop.
