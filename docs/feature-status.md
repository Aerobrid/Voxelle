# Feature status

Status vocabulary (principles.md #8): **implemented** · **experimental** · **platform-limited** ·
**unavailable** · **planned**. Updated with every change. Nothing is marked implemented unless it was
observed working by a command that was run. "experimental" = code + unit tests exist, not yet
observed end-to-end in the running app.

_Last updated: 2026-12-28 (bug fixes, resource reductions, and performance pass; see "2026-12-28" below). Previous: 2026-12-08 start at sign-in + GPU/hardware changes._

## 2026-12-28 bug fixes & performance pass
Evidence: `cargo test --lib` 160 passed / 0 failed / 2 ignored (zero warnings); `npm test` 36 passed;
`npm run build` OK (`tsc --noEmit && vite build`); `cargo build --release --features gpu-vulkan` OK
(zero warnings). Not yet exercised interactively in the running app.
| Area | Change | Status |
|---|---|---|
| Word Coach idle RAM | `EMBEDDED_DATA` changed from `OnceLock<Arc<EmbeddedData>>` to `Mutex<Weak<EmbeddedData>>` (plus cached entry count in `Lexicon::builtin_dictionaries`), freeing the parsed thesaurus immediately after discovery instead of pinning it in tray RAM | fixed (build + unit tests) |
| Second-pass UI & schema fixes | Fixed double-escaped placeholder `C:\Users\...` and truncated audit log display (now shows all fetched entries inside the scrollable container) in `Assistant.tsx`; cleared stale `llmStatus` when provider/endpoint changes in `Settings.tsx`; aligned MCP `save_vocabulary_word` register enum with real Word Coach registers | fixed (build + unit tests) |
| Overlay idle CPU | `Overlay.tsx` now runs its 60 ms bar animation interval only while `state === "recording"` (previously ran continuously while hidden/idle) | fixed (build + unit tests) |
| Recording re-renders & IPC | `Dashboard`, `VoiceOrb`, `Translation`, and `Assistant` use narrow Zustand selectors (only `VoiceOrb` bars and `<RecordingTimer />` update during recording); level monitor matches ~15 Hz (66 ms) and skips Win32 overlay visibility checks per tick | fixed (build + unit tests) |
| Dashboard data loading | Added `get_dashboard_summary` so Home queries today's stats + latest 3 rows in SQLite instead of transferring the full history table over IPC; moved `get_history`, `clear_history`, `export_history`, `list_models`, `vocab_list`, `vocab_delete_profile`, and `validate_approved_path` off the UI thread | fixed + DB test |
| Audio capture & resampling | Fixed hotplug `invalidate_stale_idle` race (re-checks idleness under `closed` before closing); pre-reserves 5 s PCM off the realtime callback; caches polyphase sinc tables; added `into_asr_rate()` and single-pass `peak_and_frame_dbfs()` | fixed + unit test |
| LLM HTTP client | Reuses one lazy shared Tokio runtime + `reqwest::Client` (`no_proxy`, no redirects); caps health-check (2 MB) and error (16 KB) bodies; single-drain zero-copy NDJSON parsing | fixed (build + unit tests) |
| Post-processing | Single-pass leftmost-longest matcher in `apply_dictionary` and `apply_snippets` prevents expansions from cascading into other rules | fixed + unit test |
| Storage & models | Escapes SQL `LIKE` wildcards (`\`, `%`, `_`) in history/vocab search; atomic sequence-backed IDs for snippets/dictionary; `LIMIT` on un-reset `recent_history_for_vocab`; single `set_edit` lock; single file open per user model in `models::describe`; `sha256_file` buffer reduced 2 MB -> 256 KB | fixed + unit test |
| Hotkeys, dictation, insertion, assistant, vocab | Lock-free `AtomicBool` fast paths for `CAPTURE`/`DRAIN` in `WH_KEYBOARD_LL`; fixed `PttPressed` setting `ptt_started` while busy; `preload_selected_model` re-reads latest selection under `asr` lock and skips redundant warmup; `real_time_factor` guards on `!pcm.is_empty()`; `mcpHttpPort` validated in `update_settings`; skipped redundant post-paste UIA COM init and final chunk sleep, bounded clipboard snapshot copies to 64 MB/format, direct UTF-16LE encoding; fixed XML entity double-decoding (`&amp;` last) and PDF stream output cap; `HashSet` lookups and single-map counting in `vocab::analyze_history` | fixed + unit tests |
| Frontend hygiene | Memoized `History`/`Vocabulary` lists; cached Tauri dynamic imports in `bridge.ts`/`TitleBar.tsx`; `Settings.tsx` avoids no-op `onBlur` writes and skips registry reads on audio hotplug; `ShortcutRecorder.tsx` uses fresh refs in DOM listeners; `store.ts` clears superseded toast timers; `Assistant.tsx` resets invalid port input on blur; `Select.tsx` guards closed `scrollIntoView` | fixed (build + unit tests) |

## 2026-12-08 start at sign-in + GPU/hardware changes
Evidence: `cargo test --lib --features gpu-vulkan` 158 passed / 0 failed / 2 ignored; `npm test`
36 passed; `npm run build` OK. Real release app (GTX 1080) driven through its own UI/IPC over the
WebView2 debug port; registry and window visibility read from outside the app.
| Feature | Status | Evidence / notes |
|---|---|---|
| Start at sign-in toggle (Settings → Privacy & App), Windows | implemented | Real app: switch on → `HKCU\...\Run\Voxelle` = `"<exe>" --autostart`; off → value and Task Manager flag removed. 4 unit tests incl. a real-registry round trip on a scratch key. An actual Windows sign-in not performed (would need a logoff) |
| Sign-in launch starts hidden in the tray; opening Voxelle again shows the same window | implemented | Real app started with the stored command line: 1 process, window hidden, model preloaded on GPU; a normal launch then showed that window (still 1 process). Tray icon itself not inspected |
| Task Manager "Startup apps: Disabled" shown in Settings | implemented | `StartupApproved` flag set to 03… → switch off + "Turned off in Task Manager" after window focus; turning it on in Voxelle restored 02… |
| Start at sign-in on macOS / Linux | unavailable | switch disabled with "Not available on this platform yet" |
| Detect the GPU whisper.cpp will use; CPU load when there is none | implemented | `examples/gpu_probe.rs`: GTX 1080 found (210 ms) and active; with `GGML_VK_VISIBLE_DEVICES=" "` → no GPU, `gpu_active: false` (previously reported true while running on CPU with flash attention) |
| Hardware change between runs (GPU added / removed / swapped, new CPU) → speeds reset + notice on Models | implemented | Real app: GPU hidden → "The GPU (NVIDIA GeForce GTX 1080) is gone…", tile "CPU · no compatible GPU found", CPU advice for Medium; GPU back → "A GPU is now available…", tile "GPU (Vulkan) · active"; Dismiss cleared it. 5 unit tests. Physical GPU swap not performed |
| Use GPU hint names the device; Models tile shows device and real backend | implemented | Real app: "Using NVIDIA GeForce GTX 1080. Falls back to the CPU automatically." |
| Vulkan build on a PC with no Vulkan loader (`vulkan-1.dll`) | open (release blocker) | The GPU build will not start there (Basic Display Adapter, many VMs). Fix planned: ggml dynamic backends or a separate CPU build (decisions.md 2026-12-08) |
| A GPU added or removed while Voxelle is running | platform-limited | ggml enumerates devices once per process; picked up on the next start |

## 2026-12-06 audit fixes
Behavior visible to the user is unchanged except where a bug produced wrong results. Evidence:
`cargo test --lib` 149 passed / 0 failed / 2 ignored. `npm test` 32 passed. `npm run build` OK.
None of these were exercised by a person in the running app.
| Fix | Status | Evidence / notes |
|---|---|---|
| Removing a model while a model load, benchmark or dictation held the speech engine could deadlock the app (settings→asr vs asr→settings lock order) | fixed (tested by build only) | `remove_model` releases `settings` before `asr`; it and `asr_capabilities` now run off the UI thread. Lock order documented in architecture.md |
| Benchmark loaded catalog models without the format + SHA-256 check | fixed | uses `dictation::ensure_model_loaded` |
| Removing a model kept its "verified" flag | fixed | flag cleared on removal |
| After a GPU load failure fell back to CPU, the model reloaded on every dictation | fixed | backend remembers the requested mode |
| A one-character `*`/`[`/`(` segment from Whisper panicked transcription | fixed + test | `single_delimiter_segments_do_not_panic` |
| A NUL or control character in a Dictionary term could panic transcription | fixed + test | `dictionary_hint_never_carries_nul_or_control_chars` |
| A lone carriage return (or U+2028/U+2029) passed insertion sanitizing and was not treated as multi-line, so it could reach a terminal | fixed + test | all line breaks normalized to `\n` before strategy selection |
| Typing that failed partway then pasted the full text (start of the text inserted twice) | fixed | partial typing now falls back to copy-only with a clear message |
| UI Automation object released after `CoUninitialize` | fixed | interface scoped inside the COM lifetime |
| Assistant: a reply with `}` before `{` panicked the tool-call parser | fixed + test | `reversed_braces_in_a_reply_are_plain_text_not_a_panic` |
| Policy: UNC (`\\host\share`), device (`\\.\`, `\\?\`) and relative paths were canonicalized before the folder check (network/device probe) | fixed + tests | lexical approved-folder check first; uniform error for missing vs. forbidden paths; NTFS alternate streams refused |
| Local LLM: redirects followed, no output cap, no overall timeout, truncated output accepted, recursive `<think>` stripping | fixed + tests | no redirects; `num_predict`/`max_tokens` 4096; 64 KB output cap; 15-minute total timeout; length-truncated or unterminated streams are errors |
| MCP HTTP: unbounded header lines/count and no timeout | fixed + test | 8 KB line cap, 64 headers (431), 15 s per connection |
| Model download: non-2xx (or unreadable) status accepted; old model deleted before the new one was moved in; two downloads at once possible | fixed | 2xx required; atomic replace; one download at a time in the core (the UI already allowed only one) |
| Retention of 0 days (only from a bad settings value) would delete all history | fixed | treated as "keep forever" |
| Filler removal deleted "um"/"er"/"ah" in non-English speech (real words in German/Portuguese); dropped the period after a sentence-final filler; "I" lowercased with auto-capitalize off | fixed + tests | `filler_removal_keeps_sentence_ends_and_respects_language`, `pronoun_i_stays_capital_without_auto_capitalize` |
| UI: shortcut recorder could save twice or keep the core capture running after closing; late download progress left a row stuck; assistant voice prompts could start a second turn; listener leaks in title bar/overlay; LLM model dropdown showed the wrong model when the saved one wasn't listed; copy buttons had no error toast | fixed | `npm run build` + `npm test` pass; not clicked through |
| Model download: redirect targets were not checked against the allowlist | fixed + test | final URL read from WinHTTP and passed through `guard_url`; `model_download_redirect_targets_are_allowlisted` |
| File policy: forbidden names matched as substrings (`.environment` refused) | fixed + test | whole-component match; `forbidden_names_match_whole_components_not_substrings` |
| `update_settings` saved any `aiCleanupMode` / `vocabRegister` string (an unknown value silently disabled cleanup or Word Coach) | fixed + test | `settings_patch_rejects_values_the_core_would_ignore` |
| `update_settings`, `select_model` and the MCP HTTP start/stop/token commands ran on the UI thread (SQLite write, socket bind, thread join) | fixed (build only) | now async through `blocking` |
| Mic open held the session lock, so stop/UI snapshot/level monitor waited on a slow device | fixed (build only) | lock released during open; a stop or cancel meanwhile drops the new recording via the generation check. Cancel itself still waits for the audio lock |
| An assistant voice prompt was dropped when the Assistant page was not open | fixed (build only) | prompt held in the store and run when the page mounts |
| Assistant system prompt omitted the `get_word_details` tool | fixed | tool listed |
| LLM total timeout 6 minutes cut off slow local models (regressed commit e074470's intent) | changed | 15 minutes; read timeout still 180 s between chunks |
| WordNet 3.0 and wordfreq data bundled without attribution | fixed | NOTICE + dependencies.md "Bundled data" |
| Readability: hint text below 4.5:1 contrast; 10.5px "soon" tag; jargon in a few hints (internal tool name, header names) | fixed (build only) | `--text-3` #6a6f80 → #7a7f91 (~4.9:1 on `--bg`); tag 11.5px; plain-language hints on Assistant MCP rows, Auto-cleanup, Word Coach intro |
| Known and **not** changed (would change functionality) | open | MCP `--mcp-allow-writes` CLI flag and the in-app write toggle auto-approve `save_vocabulary_word` without per-call approval; model download does not consult `offline_mode` (consent is the opt-in, decisions.md 2026-12-06) |

## P0 — Reliable desktop dictation
| Area | Feature | Status | Evidence / notes |
|---|---|---|---|
| 0.1 | State machine idle→recording→processing→inserting→completed/cancelled/failed | implemented | 10 state + 4 session tests pass (`cargo test`), session generation guards stale results |
| 0.1 | Mic capture (cpal), downmix, resample to 16 kHz | implemented | 2026-10-15: one process-lifetime MTA audio thread; "System default" resolved to its concrete endpoint. `capture_repeat` 20/20 rounds + real app 6/6 start/stop (was failing from round 3 with RPC_E_CHANGED_MODE); full-length audio (was missing ~0.6 s at start). One real-voice user dictation succeeded before the fix. DSP unit-tested
| 0.1 | Keep microphone ready (optional, default off) | implemented | `capture_repeat --keep`: next start 0 ms, closes after the idle timeout, cancel releases the mic. Settings dropdown not yet clicked through
| 0.1 | "Starting mic…" until first audio + slow-mic hint | experimental | `first_audio_ms` measured per recording (probe); overlay label unit-tested; not yet seen during a real Bluetooth start-up
| 0.1 | Input device selection + hotplug + level meter | experimental | `list_input_devices` (default-first sorted), Windows `IMMNotificationClient` debounced `audio_devices_changed` event + Settings auto-refresh, BT/headset retry + idle-stream invalidation; live level events |
| 0.1 | Device-disconnect recovery | experimental | cpal error → `disconnected` flag → session Failed + mic released; not exercised |
| 0.1 | Stats: each dictation counted once | implemented (fix) | Was counted twice: StrictMode double-mount left a stale result listener (async subscribe). Fixed in App.tsx; tsc + 24 tests pass |
| 0.1 | Global toggle / push-to-talk / cancel (Windows) | experimental | WH_KEYBOARD_LL hook + pure matcher (16 tests incl. Ctrl+Win chords + Start-menu mask). User's toggle hotkey started/stopped a real dictation once (2026-10-15); PTT/cancel/chords not yet exercised by a person |
| 0.1 | Shortcut recorder (press keys, incl. Win) | implemented (core) / experimental (physical keys in the dialog) | `hotkeys/capture.rs` 12 tests (role rules, Esc backs out, only owned key-ups swallowed). Real app 2026-10-17: dialog opens, 15 s idle → "Stopped listening" (no error); refusal, save-conflict and saved+toast states rendered from injected recorder events. A person pressing Ctrl+Win / a letter / Win in the dialog: not yet (manual-tests step 13) |
| 0.1 | Keyboard hook self-repair (re-installed every 30 s, after each transcription, and when the recorder opens; hook thread at time-critical priority) | experimental | Windows silently drops an LL hook that misses its timeout (likely during the user's 51 s CPU transcription → recorder saw no keys). 101 unit tests pass; app rebuilt. Not yet confirmed by a person pressing keys (manual-tests step 13) |
| 0.1 | Shortcut rules (no plain/typing keys, no Win alone, no AltGr, no layout chords that this PC uses (Ctrl+Shift / Alt+Shift allowed with one layout), no Windows shortcuts, no shared keys) | implemented | 9 new tests; real app IPC refused A, LeftWin, Ctrl+Alt, a duplicate, Win+Shift+S with readable reasons |
| 0.1 | Startup repair of saved shortcuts the rules refuse | implemented | 2 tests; real app reset the user's LeftWin push-to-talk + Ctrl+Space hands-free to defaults (logged, persisted) |
| 0.1 | Tray icon, close-to-tray, single instance | implemented (window/instance) / experimental (tray menu) | 2026-10-15 real app: WM_CLOSE → window hidden, process alive; launching a 2nd instance → 1 process, window shown. Tray created without error; menu items not yet clicked |
| 0.1 | Recording indicator overlay | experimental | window verified created hidden with WS_EX_NOACTIVATE + WS_EX_TRANSPARENT (click-through) + topmost; showing during a session not yet observed
| 0.1 | Mic released on stop/cancel/error/exit | experimental | stop verified (`mic_probe`: is_capturing=false); cancel/error/exit paths not yet observed
| 0.1 | Clear mic-permission error | experimental | cpal PermissionDenied → message; not exercised |
| 0.2 | whisper.cpp ASR behind `SpeechBackend` | implemented | `tests/asr_model.rs` transcribes corpus clip (WER ≤ 15%), 12-clip bench WER 2.0% |
| 0.2 | CPU inference | implemented | bench: base p50 1.77 s / clip (after the /O2 build fix) |
| 0.2 | GPU (Vulkan) + automatic CPU fallback | implemented (GPU, no-GPU path) / experimental (load-failure fallback) | GTX 1080 Vulkan 12–27× faster (table below); no usable GPU → CPU load observed 2026-12-08 (`gpu_probe`); fallback after a GPU load *error* written, not forced-tested |
| 0.2 | Flash attention on GPU loads | implemented | Release bench 2026-10-17 Vulkan p50: Base 105 ms, Small 240 ms, Turbo 724 ms (was 144/299/947), WER unchanged; CPU keeps it off (measured slower) |
| 0.2 | CUDA build | not pursued | No `gpu-cuda` Cargo feature exists. CUDA 12.4 rejected VS 2026 and CUDA 13 dropped the GTX 1080; Vulkan-only was decided (decisions.md 2026-10-17) |
| 0.2 | CPU advice when a heavy model runs on the CPU | implemented | 3 unit tests; real app showed it with the measured 8.1× (GPU off, Turbo) |
| 0.2 | Your own whisper.cpp model files (folder scan, select, format check each load, no checksum) | implemented | 2 tests incl. path-traversal ids; real app: listed, selected, loaded on GPU. "Open folder" button not clicked (would open Explorer on the user's desktop) |
| 0.2 | Cancellation | implemented | test: cancel mid-run → `Cancelled`, backend reusable; granularity = one encoder pass (upstream) |
| 0.2 | Missing / corrupt model → clear error, no crash | implemented | 2 unit tests (missing file, garbage file) |
| 0.2 | Model catalog, pinned SHA-256, GGML magic check, verify, select | implemented (core) | 6 model tests; 4 downloaded models matched pinned hashes |
| 0.2 | In-app model download with consent | experimental | `net::download_file_verified` (WinHTTP HTTPS streaming on allowlisted `huggingface.co` hosts, `.part` temp file, size + SHA-256 verification, cancel) + Model Manager consent modal + progress bar |
| 0.2 | Default model per machine + latency target | experimental | first run auto-selected large-v3-turbo (GPU build) via tested `recommend()`; `benchmark_models` IPC benchmarks installed models with a synthetic clip and updates `model_facts` + recommendation |
| 0.2 | Measured speed shown per model | experimental | recorded from real dictations and `benchmark_models` into Model Manager |
| 0.2 | Non-speech hallucination guard | implemented | energy gate (-45 dBFS) tested; whisper alone outputs "you" on noise (test documents it) |
| 0.3 | Insertion ladder: type → paste → copy-only (Windows) | implemented (core) / experimental (UIA check) | `insert-probe.ps1` 19/20 exact; Windows adapter now uses UI Automation (`IUIAutomation`) to detect `CurrentIsPassword` secure fields (forces copy-only) and verifies `ValuePattern` reads back after `Ctrl+V` paste |
| 0.3 | Result states inserted / copied-only / failed | implemented (logic) | never "inserted" for copy paths (tests) |
| 0.3 | Copy buttons / copy-only fallback put text on the clipboard | implemented | 2026-10-15: real app `copy_text` IPC → read back by another process. Deliberate copies are normal Win+V history entries, verified by read-back before reporting success (2 real-clipboard tests). History Copy button not clicked yet (history was empty)
| 0.3 | Elevated / terminal / remote-desktop / no-focus handling | experimental | detection code + tests for rules; not exercised against real elevated app |
| 0.4 | Settings UI (shortcuts, mic, language, GPU, history on/off, retention) | experimental | editable + validated; persisted in SQLite (tests); not yet clicked through in the app
| 0.4 | History copy / correct / delete / clear / export; raw kept separate from edits | experimental | SQLite store, trigger makes raw_transcript immutable (tested); export to Downloads as JSON. 2026-10-15: user's real dictations appear in History (4 entries); grouped by day + search (helpers unit-tested); copy/delete buttons not yet clicked by a person
| UI | v3 "graphite" restyle (2026-12-06): no gradients, solid indigo primary, highlighted segmented tabs in Word Coach, distinct Word Coach icon, reworded own-window copy-only message, overlay recolored; every class name kept | experimental | `npm run build` OK, class audit: every class used in TSX is styled. Not yet screenshotted in the running app |
| UI | v2 design: frameless window + own title bar, sidebar, voice orb, grouped settings, switches | implemented | ui-direction.md v2. Real app screenshots reviewed for Home (idle + recording), History, Settings, Models, Privacy. Title bar: maximize/restore and close→tray verified via the real buttons; minimize not exercised. Shortcuts saved in canonical form (test) |
| UI | Toasts (copy, save, shortcut confirmations), custom rounded dropdown, recorder dialog, bundled Inter + JetBrains Mono | implemented | Real app screenshots 2026-10-17: Home, Settings (aligned key fields, open dropdown flips up near the edge), dialog states, toast after a shortcut save. Select type-ahead unit-tested. History Copy toast not clicked (would overwrite the user's clipboard) |
| UI | Stats page (this session's timings, typical stop→text/speed, per-model measured speed); slow-mic note moved here from Home | implemented (empty + model table) / experimental (per-dictation rows) | Real app: empty state + model table with the measured Turbo CPU speed. Rows appear after a dictation (not run: would record the user's mic) |
| 0.4 | Punctuation / capitalization / filler removal | experimental | deterministic `postprocess.rs` wired to Settings toggles (`punctuation`, `autoCapitalize`, `removeFillerWords`); 3 unit tests pass |
| 0.4 | SQLite persistence (settings, history, model facts, migrations, retention) | implemented | 9 storage tests incl. reopen-from-file, migration refusal of newer schema, SQL-injection text stored verbatim; DB created on real app start
| DoD | End-to-end offline loop from another app, measured | planned | needs app run with mic + hotkey; see manual-tests.md |

### ASR benchmark (2026-10-14, `scripts/bench-asr.ps1`, 12 TTS clips 3.9–5.5 s, en)
Xeon W-2235 (6C/12T, AVX-512, 6 threads) vs GTX 1080 8 GB (Vulkan 1.4.312, driver 582.28).
| Model | CPU p50 | CPU RTF | Vulkan p50 | Vulkan RTF | Vulkan VRAM | Load (GPU) | WER |
|---|---|---|---|---|---|---|---|
| base q5_1 | 1774 ms | 0.378 | 144 ms | 0.030 | +300 MB | 404 ms | 2.0% |
| small q5_1 | 5235 ms | 1.123 | 299 ms | 0.063 | +532 MB | 559 ms | 2.0% |
| medium q5_0 | 15085 ms | 3.251 | 720 ms | 0.153 | +1048 MB | 1280 ms | 2.0% |
| large-v3-turbo q5_0 | 25870 ms | 5.557 | 947 ms | 0.203 | +988 MB | 1168 ms | 2.0% |

GPU with flash attention (2026-10-17, release bench, same corpus): Base 105 ms (RTF 0.022), Small
240 ms (0.050), Turbo 724 ms (0.154); WER 2.0%. CPU threads (Small): 6 → RTF 1.27, 8 → 1.08, 11 → 1.05.
WER is identical across models (the same 3 normalization misses: "nine"→"9", "twelve"→"12",
"Our"→"are"): this synthetic corpus is too clean to rank accuracy. A real-voice corpus is a TODO.

## Security controls (01-security.md §7) — status: implemented / tested / not yet
| Control | Status |
|---|---|
| Core ASR runs with no tools/fs/network | implemented (whisper backend has no I/O besides the model file) |
| Renderer context isolation + strict CSP + validated IPC | partial — CSP on both pages, renderer only `core:default`; settings patch rejects unknown keys |
| Transcript rendered as text, never HTML | implemented (React text nodes / textarea only) |
| Insertion strips control chars, never auto-submits | tested (sanitize tests incl. ESC sequences; line breaks never typed) |
| Clipboard save/restore safe | tested (real round-trip, sequence-number guard) |
| Dictated text kept out of Win+V history / cloud clipboard | implemented (format flags), not independently verified |
| Model format allowlist + SHA-256 | tested (GGML magic + pinned hashes for catalog models). Files the user adds: GGML magic + plain-file-in-folder check before every load, no hash exists — labeled "no published checksum" in the UI (decisions 2026-10-17) |
| Network egress deny-by-default via single module | tested | `src-tauri/src/net/mod.rs` (`guard_url` allows loopback HTTP even when offline, blocks non-allowlisted / insecure remote URLs; 4 unit tests pass) |
| Path canonicalize + allowlist (tools) | tested | `policy::resolve_approved_path` checks the path lexically against approved folders before any filesystem access (refuses UNC, device, relative and alternate-stream paths), then canonicalizes and rejects traversal, `.ssh`/`.env`/`voxelle.db`, and forbidden roots (unit + red-team tests pass, 2026-12-06) |
| Policy engine deny-by-default | tested | `src-tauri/src/policy/mod.rs` (`PolicyEngine` schemas, risk tiers, single-use arg-hash-bound approval tokens, 32 KB output cap, 5-call limit, SQLite `policy_audit_log`) |
| Red-team injection fixtures + malicious mock model | tested | `assistant::red_team_tests` passes (prompt injections + self-approval spoofing blocked against `MaliciousMockModel`) |

## Later priorities
| Priority | Status | Evidence / notes |
|---|---|---|
| P1 Local AI text cleanup & rewriting | experimental | `llm/mod.rs` (Ollama + OpenAI-compatible via `net::guard_url`), async `cleanup_result` post-dictation, Settings controls, Dashboard inline `Clean up` / `Concise` / `Pro` / `Original` (raw transcript immutable in SQLite); 2 unit tests pass |
| P2 Dictation translation | experimental | `translate/mod.rs` + `asr::whisper` `set_translate` + `Translate` hotkey + `Translation` page + missing-model guard; 2 unit tests pass |
| P3 Word Coach / Vocabulary | experimental | SQLite `vocab_words` + `vocab_seen`, embedded WordNet 3.0-based lexicon (>20,000 entries, `builtin_lexicon.tsv.gz`), `analyze_history`, discovery/ranking/known-word exclusion, `Word Coach` page; 13 `vocab` unit tests pass (2026-12-06). `Lexicon::load` ignores `<model_dir>/dictionaries`, so the "open dictionary folder" command opens a folder nothing reads (no UI calls it) |
| P4 Voice AI assistant + PolicyEngine | experimental | `policy/mod.rs` + `assistant/mod.rs` + `Assistant` hotkey + explicit approval UI + approved folders + audit log; 5 unit/red-team tests pass |
| P5 Local MCP server | experimental | `mcp/mod.rs` (`voxelle --mcp` stdio + optional loopback `127.0.0.1` HTTP with Host/Origin/Bearer auth, 6 scoped tools, `docs/mcp-setup.md`); 3 unit/integration tests pass |
| P6 Performance & future | planned | Deferred post-feature hardening items |

## Project foundation
| Item | Status | Evidence |
|---|---|---|
| Repo audit (empty → default stack) | implemented | decisions.md; `git log` empty before scaffold |
| Docs: architecture / roadmap / feature-status | implemented | this file + siblings created |
| UI direction + palette from logo | implemented | ui-direction.md |
| .gitignore from template | implemented | `.gitignore` created; verify no ignored file staged before commit |
| Branding organized (master SVG) | implemented | `assets/branding/voxelle-logo-master.svg` |
| Reference survey (Handy/OpenWhispr + 2) | implemented | docs/reference-survey.md written (4 projects, licenses read) |
| Tauri + React/TS scaffold | implemented | hand-rolled Tauri 2 + React/Vite; builds |
| Frontend builds (Node only) | implemented | `npm run build` → tsc + vite OK (62 modules); `npm test` → 5/5 pass |
| App icons derived from logo | implemented | `scripts/make-icon.mjs` → `tauri icon` full set in `src-tauri/icons/` |
| Rust core compiles + tests pass | implemented | 2026-10-14: `cargo test` 63 unit + 4 model tests pass (Vulkan build)

