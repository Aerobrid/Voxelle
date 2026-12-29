//! Dictation controller: the one place that drives a session through
//! start → record → stop → transcribe → insert. Both UI commands and global hotkeys call these
//! functions; they block, so callers run them on worker threads, never the UI thread.
//!
//! Locks are held briefly and never across transcription, so the UI can always read the state
//! and cancel stays responsive.

use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::app_state::AppState;
use crate::asr::{AsrError, LoadOptions};
use crate::audio::{CapturedAudio, ASR_SAMPLE_RATE};
use crate::insert::{sanitize_for_insertion, InsertOutcome, InsertResult};
use crate::models::{self, catalog_entry, Verify};
use crate::session::{Event, SessionSnapshot, SessionState};
use crate::storage::HistoryEntry;

pub const SESSION_EVENT: &str = "session_update";
pub const RESULT_EVENT: &str = "dictation_result";

/// Shorter clips are almost always accidental taps; whisper also hallucinates on them.
const MIN_RECORDING_MS: u64 = 300;
/// Peak below this means the mic delivered digital silence (muted/wrong device).
const SILENCE_PEAK: f32 = 1e-4;

/// Timings for one dictation, reported to the UI and used for the P0 measurements.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationMetrics {
    /// Hotkey/UI request → microphone stream running.
    pub start_latency_ms: u64,
    /// Recording start → first samples from the device (Bluetooth headsets: often 1-3 s).
    /// Speech before this is lost; `None` if the device delivered nothing.
    pub first_audio_ms: Option<u64>,
    /// The mic was still open from the previous dictation ("keep microphone ready").
    pub mic_was_ready: bool,
    pub audio_ms: u64,
    pub model_load_ms: u64,
    pub transcribe_ms: u64,
    /// Stop request → transcript ready.
    pub stop_to_transcript_ms: u64,
    /// Stop request → insertion attempt finished.
    pub stop_to_insert_ms: u64,
    pub real_time_factor: f32,
    pub gpu: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationResult {
    pub history_id: Option<String>,
    /// Recognized text exactly as produced by the speech model (never AI-edited).
    pub transcript: String,
    /// Post-processed or AI-cleaned text when different from `transcript`.
    pub edited_text: Option<String>,
    pub language: Option<String>,
    pub insert: InsertResult,
    pub metrics: DictationMetrics,
}

fn state(app: &AppHandle) -> tauri::State<'_, AppState> {
    app.state::<AppState>()
}

fn emit(app: &AppHandle, snap: &SessionSnapshot) {
    state(app).session_active.store(
        matches!(snap.state, SessionState::Recording | SessionState::Processing),
        std::sync::atomic::Ordering::SeqCst,
    );
    crate::overlay::sync(app, snap, snap.generation);
    let _ = app.emit(SESSION_EVENT, snap.clone());
}

/// Apply a failure event for `generation` (if still current) with a user-facing message.
fn fail(app: &AppHandle, generation: u64, event: Event, message: String) -> String {
    let st = state(app);
    let mut session = st.session.lock().unwrap();
    if session.generation() == generation && session.apply(event).is_ok() {
        session.set_message(message.clone());
        emit(app, &session.snapshot());
    }
    message
}

pub fn start(app: &AppHandle) -> Result<(), String> {
    start_mode(app, crate::app_state::SessionMode::Dictation)
}

pub fn start_mode(app: &AppHandle, mode: crate::app_state::SessionMode) -> Result<(), String> {
    let requested = Instant::now();
    let st = state(app);
    let device = st.settings.lock().unwrap().input_device_id.clone();

    let generation = {
        let mut session = st.session.lock().unwrap();
        session.apply(Event::Start).map_err(|e| e.to_string())?;
        *st.session_mode.lock().unwrap() = mode;
        st.asr_cancel.reset();
        session.generation()
    };

    // The mic opens without the session lock: a slow device must not block Cancel or the UI.
    // Never wait for `session` while holding `audio` (cancel takes them in the other order).
    let was_open = st.audio.lock().unwrap().is_open();
    let opened = st.audio.lock().unwrap().start(device.as_deref());

    let mut session = st.session.lock().unwrap();
    // Cancelled, stopped or superseded while the mic was opening: those paths own the mic now.
    let still_ours = session.generation() == generation && session.state() == SessionState::Recording;
    if let Err(e) = opened {
        if still_ours {
            st.audio.lock().unwrap().abort(); // release the mic on failure
            let _ = session.apply(Event::DeviceError);
            session.set_message(e.to_string());
            emit(app, &session.snapshot());
        }
        return Err(e.to_string());
    }
    if !still_ours {
        return Ok(());
    }
    let start_latency_ms = requested.elapsed().as_millis() as u64;
    emit(app, &session.snapshot());
    drop(session);
    eprintln!("[voxelle] recording started ({start_latency_ms} ms)");
    st.last_start_latency_ms.store(start_latency_ms, std::sync::atomic::Ordering::Relaxed);
    st.last_mic_was_ready.store(was_open, std::sync::atomic::Ordering::Relaxed);

    spawn_level_monitor(app.clone(), generation);
    Ok(())
}

/// Pushes level/elapsed to the UI while recording and turns a device disconnect into a clean
/// failure (mic released) instead of a hung session.
fn spawn_level_monitor(app: AppHandle, generation: u64) {
    let started = Instant::now();
    std::thread::spawn(move || loop {
        // Match the overlay/orb animation cadence (~15 Hz) and skip Win32 overlay visibility
        // queries on every level tick since the overlay is already shown for this state.
        std::thread::sleep(Duration::from_millis(66));
        let st = state(&app);
        let mut session = st.session.lock().unwrap();
        if session.generation() != generation || session.state() != SessionState::Recording {
            return;
        }
        let (level, disconnected, ready) = {
            let audio = st.audio.lock().unwrap();
            (audio.level(), audio.disconnected(), audio.first_audio_ms().is_some())
        };
        if disconnected {
            st.audio.lock().unwrap().abort();
            let _ = session.apply(Event::DeviceError);
            session.set_message("Microphone disconnected — recording stopped. Reconnect it or pick another input in Settings.");
            emit(&app, &session.snapshot());
            return;
        }
        session.set_level(level);
        session.set_mic_ready(ready);
        session.set_elapsed_ms(started.elapsed().as_millis() as u64);
        let _ = app.emit(SESSION_EVENT, session.snapshot());
    });
}

pub fn cancel(app: &AppHandle) -> Result<(), String> {
    let st = state(app);
    let mut session = st.session.lock().unwrap();
    session.apply(Event::Cancel).map_err(|e| e.to_string())?;
    st.asr_cancel.cancel(); // stops whisper at its next abort check; no asr lock needed
    st.audio.lock().unwrap().abort(); // release mic (no-op if already stopped)
    emit(app, &session.snapshot());
    Ok(())
}

/// Toggle semantics for a single hotkey: start when idle/terminal, stop when recording.
/// Presses during processing/inserting are ignored (never a second session).
pub fn toggle(app: &AppHandle) -> Result<(), String> {
    toggle_mode(app, crate::app_state::SessionMode::Dictation)
}

pub fn toggle_mode(app: &AppHandle, mode: crate::app_state::SessionMode) -> Result<(), String> {
    let current = state(app).session.lock().unwrap().state();
    match current {
        SessionState::Recording => stop(app).map(|_| ()),
        s if s == SessionState::Idle || s.is_terminal() => start_mode(app, mode),
        _ => Ok(()),
    }
}

pub fn stop(app: &AppHandle) -> Result<DictationResult, String> {
    let stop_requested = Instant::now();
    let st = state(app);
    let generation = {
        let mut session = st.session.lock().unwrap();
        session.apply(Event::Stop).map_err(|e| e.to_string())?;
        emit(app, &session.snapshot());
        session.generation()
    };

    let (captured, first_audio_ms) = {
        let mut audio = st.audio.lock().unwrap();
        let first = audio.first_audio_ms();
        (audio.stop(), first) // releases the device unless "keep microphone ready" is on
    };
    let captured = match captured {
        Ok(c) => c,
        Err(e) => return Err(fail(app, generation, Event::AsrError, e.to_string())),
    };
    if let Some(problem) = audio_problem(&captured) {
        return Err(fail(app, generation, Event::AsrError, problem));
    }

    let mode = *st.session_mode.lock().unwrap();
    let (
        language,
        use_gpu,
        model_id,
        store,
        save_translations,
        save_ai_edits,
        cleanup_opts,
        ai_mode,
        llm_cfg,
        custom_prompt,
        tr_src,
        tr_tgt,
        tr_eng,
    ) = {
        let s = st.settings.lock().unwrap();
        let lang = if mode == crate::app_state::SessionMode::Translate {
            (s.translate_source_lang != "auto").then(|| s.translate_source_lang.clone())
        } else {
            (s.language != "auto").then(|| s.language.clone())
        };
        let opts = crate::postprocess::CleanupOptions {
            punctuation: s.punctuation,
            auto_capitalize: s.auto_capitalize,
            remove_filler_words: s.remove_filler_words,
            english: true,
        };
        (
            lang,
            s.prefer_gpu,
            s.selected_speech_model_id.clone(),
            s.store_transcripts,
            s.save_translations_in_history,
            s.save_ai_edits_in_history,
            opts,
            s.ai_cleanup_mode.clone(),
            crate::llm::LlmConfig::from_settings(&s),
            s.cleanup_prompt.clone(),
            s.translate_source_lang.clone(),
            s.translate_target_lang.clone(),
            s.translate_engine.clone(),
        )
    };

    let mut metrics = DictationMetrics {
        start_latency_ms: st.last_start_latency_ms.load(std::sync::atomic::Ordering::Relaxed),
        first_audio_ms,
        mic_was_ready: st.last_mic_was_ready.load(std::sync::atomic::Ordering::Relaxed),
        audio_ms: captured.duration_ms(),
        ..Default::default()
    };

    let dict_rules: Vec<crate::postprocess::DictionaryRule> = st
        .store
        .list_dictionary_entries()
        .unwrap_or_default()
        .into_iter()
        .filter(|d| d.enabled)
        .map(|d| crate::postprocess::DictionaryRule {
            spoken: d.spoken,
            term: d.term,
        })
        .collect();
    let snippet_rules: Vec<crate::postprocess::SnippetRule> = if mode == crate::app_state::SessionMode::Dictation {
        st.store
            .list_snippets()
            .unwrap_or_default()
            .into_iter()
            .filter(|s| s.enabled)
            .map(|s| crate::postprocess::SnippetRule {
                trigger: s.trigger,
                expansion: s.expansion,
            })
            .collect()
    } else {
        Vec::new()
    };
    let dictionary_hint = build_dictionary_hint(&dict_rules);

    let pcm = captured.into_asr_rate();
    let mut use_whisper_translate = false;
    let transcribed = {
        let mut asr = st.asr.lock().unwrap();
        let load_started = Instant::now();
        if let Err(e) = ensure_model_loaded(&st, asr.as_mut(), model_id.as_deref(), use_gpu) {
            drop(asr);
            return Err(fail(app, generation, Event::AsrError, e));
        }
        metrics.model_load_ms = load_started.elapsed().as_millis() as u64;
        metrics.gpu = asr.capabilities().gpu_active;
        if mode == crate::app_state::SessionMode::Translate {
            if let Err(e) = crate::translate::check_translation_ready(
                &tr_eng,
                &tr_tgt,
                asr.capabilities().multilingual,
                &llm_cfg.model,
            ) {
                drop(asr);
                return Err(fail(app, generation, Event::AsrError, e.to_string()));
            }
            use_whisper_translate = crate::translate::can_use_whisper_translate(
                &tr_eng,
                &tr_tgt,
                asr.capabilities().multilingual,
            );
        }
        asr.set_dictionary_hint(dictionary_hint.as_deref());
        let t = Instant::now();
        let r = asr.transcribe_with_translate(&pcm, language.as_deref(), use_whisper_translate, &st.asr_cancel);
        asr.set_dictionary_hint(None);
        metrics.transcribe_ms = t.elapsed().as_millis() as u64;
        r
    };
    metrics.stop_to_transcript_ms = stop_requested.elapsed().as_millis() as u64;
    crate::hotkeys::refresh_hook(); // transcription may have starved the hook thread
    metrics.real_time_factor = if !pcm.is_empty() {
        metrics.transcribe_ms as f32 / (pcm.len() as f32 * 1000.0 / ASR_SAMPLE_RATE as f32)
    } else {
        0.0
    };

    if transcribed.is_ok() {
        if let Some(id) = model_id.as_deref() {
            // "Measured speed on this machine" for the model manager comes from real dictations.
            let backend = match crate::asr::GPU_BACKEND {
                Some(api) if metrics.gpu => format!("GPU ({api})"),
                _ if metrics.gpu => "GPU".to_string(),
                _ => "CPU".to_string(),
            };
            let rtf = metrics.real_time_factor;
            st.update_facts(id, |f| {
                f.measured_rtf = Some(rtf);
                f.measured_backend = Some(backend);
            });
        }
    }

    let transcription = match transcribed {
        Ok(t) => t,
        Err(AsrError::Cancelled) => return Err("cancelled".into()),
        Err(e) => return Err(fail(app, generation, Event::AsrError, e.to_string())),
    };
    if transcription.text.is_empty() {
        return Err(fail(
            app,
            generation,
            Event::AsrError,
            "No speech recognized. Try speaking closer to the microphone.".into(),
        ));
    }

    if mode == crate::app_state::SessionMode::Assistant {
        {
            let mut session = st.session.lock().unwrap();
            if session.generation() != generation || session.state() != SessionState::Processing {
                return Err("cancelled".into());
            }
            session.apply(Event::TranscriptReady).map_err(|e| e.to_string())?;
            emit(app, &session.snapshot());
            if session.apply(Event::Inserted).is_ok() {
                emit(app, &session.snapshot());
            }
        }
        let _ = app.emit("assistant_voice_prompt", serde_json::json!({ "prompt": transcription.text }));
        crate::tray::show_main(app);
        return Ok(DictationResult {
            history_id: None,
            transcript: transcription.text,
            edited_text: None,
            language: transcription.language,
            insert: InsertResult {
                outcome: InsertOutcome::Inserted,
                method: "assistant".into(),
                message: None,
            },
            metrics,
        });
    }

    let mut ai_generated = false;
    let (edited_text, translation_out, history_edited_text) = if mode == crate::app_state::SessionMode::Translate {
        if use_whisper_translate {
            let out = crate::translate::TranslationOutput {
                source_text: transcription.text.clone(),
                translated_text: transcription.text.clone(),
                source_language: transcription.language.clone().unwrap_or(tr_src),
                target_language: tr_tgt,
                engine_used: "whisper-to-english".into(),
                latency_ms: metrics.transcribe_ms,
                is_local: true,
            };
            (None, Some(out), None)
        } else {
            let provider = match crate::llm::HttpLlmProvider::new(llm_cfg.clone()) {
                Ok(p) => p,
                Err(e) => return Err(fail(app, generation, Event::AsrError, e.to_string())),
            };
            let out = match crate::translate::translate_text_with(
                &provider,
                &transcription.text,
                &tr_src,
                &tr_tgt,
                &st.asr_cancel,
            ) {
                Ok(o) => o,
                Err(crate::translate::TranslateError::Cancelled) => return Err("cancelled".into()),
                Err(e) => return Err(fail(app, generation, Event::AsrError, e.to_string())),
            };
            let tr_text = out.translated_text.clone();
            (Some(tr_text.clone()), Some(out), Some(tr_text))
        }
    } else {
        let spoken_english = transcription.language.as_deref().is_none_or(|l| l == "en");
        let postprocessed = crate::postprocess::apply(
            &transcription.text,
            crate::postprocess::CleanupOptions { english: spoken_english, ..cleanup_opts },
        );
        let after_dict = crate::postprocess::apply_dictionary(&postprocessed, &dict_rules);
        let (det_text, exact_snippet) = match crate::postprocess::apply_snippets(&after_dict, &snippet_rules) {
            crate::postprocess::SnippetMatch::Exact(exp) => (exp, true),
            other => (other.into_text(), false),
        };
        let det_edit = (det_text != transcription.text && !det_text.is_empty())
            .then_some(det_text.clone());
        let mut final_edit = det_edit.clone();
        if !exact_snippet && ai_mode != "off" {
            if llm_cfg.model.trim().is_empty() {
                eprintln!("[voxelle] auto-cleanup ({ai_mode}) skipped: no LLM model configured in Settings");
            } else if let Ok(action) = crate::llm::CleanupAction::parse(&ai_mode) {
                match crate::llm::HttpLlmProvider::new(llm_cfg.clone()) {
                    Ok(provider) => match crate::llm::run_cleanup(
                        &provider,
                        action,
                        &after_dict,
                        &custom_prompt,
                        &st.asr_cancel,
                    ) {
                        Ok(res) => {
                            ai_generated = true;
                            let reapplied = crate::postprocess::apply_dictionary(&res.text, &dict_rules);
                            let cleaned = crate::postprocess::apply_snippets(&reapplied, &snippet_rules).into_text();
                            let changed = cleaned != det_text;
                            eprintln!(
                                "[voxelle] auto-cleanup ({ai_mode}, {} ms): changed={changed}",
                                res.latency_ms
                            );
                            if cleaned != transcription.text && !cleaned.is_empty() {
                                final_edit = Some(cleaned);
                            }
                        }
                        Err(crate::llm::LlmError::Cancelled) => return Err("cancelled".into()),
                        Err(e) => {
                            eprintln!("[voxelle] auto-cleanup fallback to deterministic text: {e}");
                        }
                    },
                    Err(e) => {
                        eprintln!("[voxelle] auto-cleanup skipped ({e})");
                    }
                }
            }
        }
        let hist_edit = if ai_generated && !save_ai_edits {
            det_edit
        } else {
            final_edit.clone()
        };
        (final_edit, None, hist_edit)
    };

    {
        let mut session = st.session.lock().unwrap();
        if session.generation() != generation || session.state() != SessionState::Processing {
            return Err("cancelled".into()); // cancelled while processing/cleaning: discard
        }
        session.apply(Event::TranscriptReady).map_err(|e| e.to_string())?;
        emit(app, &session.snapshot());
    }

    if let Some(tr) = translation_out {
        let _ = app.emit("translation_result", tr);
    }

    // Persist the RAW transcript (never overwritten by AI/cleanup output) unless disabled.
    // Voice translations are excluded from History unless `save_translations` is enabled.
    let should_store = store && (mode != crate::app_state::SessionMode::Translate || save_translations);
    let history_id = should_store.then(|| {
        // Unique across restarts: time-based plus a per-run counter.
        let id = format!(
            "h{}-{}",
            chrono::Utc::now().timestamp_micros(),
            st.id_counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let saved = st.store.insert_history(
            &HistoryEntry {
                id: id.clone(),
                created_at: chrono::Utc::now().to_rfc3339(),
                raw_transcript: transcription.text.clone(),
                edited_text: history_edited_text,
                duration_ms: metrics.audio_ms,
                language: transcription.language.clone(),
            },
        );
        st.apply_retention();
        match saved {
            Ok(()) => Some(id),
            Err(e) => {
                eprintln!("[voxelle] could not save history: {e}");
                None
            }
        }
    }).flatten();

    let text_to_insert = edited_text.as_deref().unwrap_or(&transcription.text);
    let sanitized = sanitize_for_insertion(text_to_insert);
    let insert = st.inserter.lock().unwrap().insert(&sanitized);
    metrics.stop_to_insert_ms = stop_requested.elapsed().as_millis() as u64;
    {
        let mut session = st.session.lock().unwrap();
        let event = match insert.outcome {
            InsertOutcome::Inserted => Event::Inserted,
            InsertOutcome::CopiedOnly => Event::CopiedOnly,
            InsertOutcome::Failed => Event::InsertError,
        };
        if session.generation() == generation && session.apply(event).is_ok() {
            if let Some(m) = &insert.message {
                session.set_message(m.clone());
            }
            emit(app, &session.snapshot());
        }
    }

    eprintln!(
        "[voxelle] dictation: audio {} ms, load {} ms, transcribe {} ms, stop→text {} ms, stop→insert {} ms, rtf {:.3}, gpu {}, outcome {:?}",
        metrics.audio_ms,
        metrics.model_load_ms,
        metrics.transcribe_ms,
        metrics.stop_to_transcript_ms,
        metrics.stop_to_insert_ms,
        metrics.real_time_factor,
        metrics.gpu,
        insert.outcome
    );
    let result = DictationResult {
        history_id,
        transcript: transcription.text,
        edited_text,
        language: transcription.language,
        insert,
        metrics,
    };
    let _ = app.emit(RESULT_EVENT, result.clone());
    Ok(result)
}

fn audio_problem(c: &CapturedAudio) -> Option<String> {
    if c.duration_ms() < MIN_RECORDING_MS {
        return Some("Recording too short — speak before stopping, or hold push-to-talk longer.".into());
    }
    let (peak, frame_dbfs) = crate::audio::peak_and_frame_dbfs(&c.pcm, c.sample_rate);
    if peak < SILENCE_PEAK {
        return Some(
            "The microphone delivered only silence. Check that it is not muted and that the right input is selected.".into(),
        );
    }
    if frame_dbfs < crate::audio::SPEECH_FLOOR_DBFS {
        return Some("No speech detected — the recording was too quiet. Try speaking closer to the microphone.".into());
    }
    None
}

/// Load the selected model if it is not already loaded. Verifies format + SHA-256 once per run
/// before handing the file to the native loader.
pub fn ensure_model_loaded(
    st: &AppState,
    asr: &mut dyn crate::asr::SpeechBackend,
    model_id: Option<&str>,
    use_gpu: bool,
) -> Result<(), String> {
    let id = model_id.ok_or_else(|| AsrError::NoModel.to_string())?;
    let opts = LoadOptions {
        use_gpu,
        threads: crate::asr::default_threads(),
    };
    if id.starts_with(models::USER_MODEL_PREFIX) {
        // The user's own file: no pinned checksum exists, so it is re-checked for the whisper.cpp
        // format (and that it is still a plain file inside the model folder) before every load.
        let user = models::user_model(&st.model_dir(), id).ok_or_else(|| {
            format!("Your model file for '{id}' is missing or is not a whisper.cpp model. Choose another in Models.")
        })?;
        return asr.load(&user.path, &opts).map_err(|e| e.to_string());
    }
    let entry = catalog_entry(id).ok_or_else(|| format!("Unknown model '{id}'."))?;
    let path = models::model_path(&st.model_dir(), entry);
    if !models::is_installed(&st.model_dir(), entry) {
        return Err(format!(
            "{} is not installed (expected {}). Install it in Model Manager.",
            entry.name,
            path.display()
        ));
    }
    if !st.facts(id).integrity_verified {
        if !models::has_ggml_magic(&path).map_err(|e| e.to_string())? {
            return Err(format!("{} is not a whisper.cpp model file.", path.display()));
        }
        match models::verify_file(&path, entry.size_bytes, entry.sha256).map_err(|e| e.to_string())? {
            Verify::Ok => {
                st.update_facts(id, |f| f.integrity_verified = true);
            }
            other => {
                return Err(format!(
                    "{} failed its integrity check ({other:?}). Remove and reinstall it.",
                    entry.name
                ))
            }
        }
    }
    asr.load(&path, &opts).map_err(|e| e.to_string())
}

/// Load (and warm up) the selected model in the background so the first dictation doesn't pay for
/// model load and GPU pipeline setup (~1-2 s on the dev machine). Safe to call repeatedly.
/// Re-reads the latest selection after taking `asr` so rapid model/GPU switches never finish out
/// of order, and skips the warmup pass when the right model is already loaded.
pub fn preload_selected_model(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let st = state(&app);
        let t = Instant::now();
        let mut asr = st.asr.lock().unwrap();
        // Lock order is always `asr` before `settings`.
        let (model_id, use_gpu) = {
            let s = st.settings.lock().unwrap();
            (s.selected_speech_model_id.clone(), s.prefer_gpu)
        };
        let Some(id) = model_id.as_deref() else {
            return;
        };
        let expected_path = models::resolve_path(&st.model_dir(), id);
        let was_loaded = expected_path.is_some()
            && asr.loaded_model() == expected_path.as_deref()
            && asr.capabilities().gpu_active == (use_gpu && crate::asr::GPU_COMPILED && !crate::asr::gpu_devices().is_empty());
        match ensure_model_loaded(&st, asr.as_mut(), Some(id), use_gpu) {
            Ok(()) if !was_loaded => {
                // One short pass compiles GPU pipelines / touches weights. Low-level tone, not
                // silence, so whisper does not spend time in its temperature-fallback retries.
                let warm: Vec<f32> = (0..ASR_SAMPLE_RATE as usize)
                    .map(|i| 0.01 * (i as f32 * 0.07).sin())
                    .collect();
                let _ = asr.transcribe(&warm, Some("en"), &crate::asr::CancelToken::default());
                eprintln!("[voxelle] model ready in {} ms (gpu: {})", t.elapsed().as_millis(), asr.capabilities().gpu_active);
            }
            Ok(()) => {}
            Err(e) => eprintln!("[voxelle] model preload failed: {e}"),
        }
    });
}

fn build_dictionary_hint(rules: &[crate::postprocess::DictionaryRule]) -> Option<String> {
    if rules.is_empty() {
        return None;
    }
    let mut seen = std::collections::HashSet::new();
    let mut hint = String::new();
    for r in rules {
        let term = r.term.trim();
        if term.is_empty() || !seen.insert(term.to_ascii_lowercase()) {
            continue;
        }
        let next_len = hint.len() + term.len() + if hint.is_empty() { 0 } else { 2 };
        if next_len > 220 {
            break;
        }
        if !hint.is_empty() {
            hint.push_str(", ");
        }
        hint.push_str(term);
    }
    (!hint.is_empty()).then_some(hint)
}
