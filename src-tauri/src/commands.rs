//! Tauri IPC command layer. The renderer calls only these validated commands (no direct OS access).
//! Anything that can block (mic open, transcription, hashing) runs on a blocking worker thread.

use tauri::{AppHandle, State};

use crate::app_state::AppState;
use crate::asr::Capabilities;
use crate::audio::InputDevice;
use crate::dictation::{self, DictationResult};
use crate::models::{self, catalog_entry, ModelInfo, Verify};
use crate::session::SessionSnapshot;
use crate::storage::{HistoryEntry, Settings};

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("worker failed: {e}"))?
}

#[tauri::command]
pub fn get_session_snapshot(state: State<AppState>) -> SessionSnapshot {
    state.session.lock().unwrap().snapshot()
}

#[tauri::command]
pub async fn start_dictation(app: AppHandle) -> Result<(), String> {
    blocking(move || dictation::start(&app)).await
}

#[tauri::command]
pub async fn stop_dictation(app: AppHandle) -> Result<DictationResult, String> {
    blocking(move || dictation::stop(&app)).await
}

#[tauri::command]
pub async fn cancel_dictation(app: AppHandle) -> Result<(), String> {
    blocking(move || dictation::cancel(&app)).await
}

#[tauri::command]
pub fn get_settings(state: State<AppState>) -> Settings {
    state.settings.lock().unwrap().clone()
}

/// Values the core acts on; anything else would be saved and then silently ignored.
const VOCAB_REGISTERS: &[&str] = &["any", "everyday", "academic", "literary", "technical", "historical", "advanced"];

fn validate_patch_values(patch: &serde_json::Value) -> Result<(), String> {
    if let Some(mode) = patch.get("aiCleanupMode") {
        let mode = mode.as_str().ok_or("aiCleanupMode must be a string")?;
        if mode != "off" {
            crate::llm::CleanupAction::parse(mode)?;
        }
    }
    if let Some(reg) = patch.get("vocabRegister") {
        let reg = reg.as_str().ok_or("vocabRegister must be a string")?;
        if !VOCAB_REGISTERS.contains(&reg) {
            return Err(format!("unknown Word Coach style: {reg}"));
        }
    }
    if let Some(port) = patch.get("mcpHttpPort") {
        let p = port.as_u64().ok_or("mcpHttpPort must be an integer")?;
        if p != 0 && !(1024..=65535).contains(&p) {
            return Err("MCP HTTP port must be 0 (default) or between 1024 and 65535".into());
        }
    }
    Ok(())
}

/// Off the UI thread: it writes SQLite and may wait on the audio lock.
#[tauri::command]
pub async fn update_settings(app: AppHandle, patch: serde_json::Value) -> Result<Settings, String> {
    blocking(move || {
        use tauri::Manager;
        apply_settings_patch(&app, &app.state::<AppState>(), patch)
    })
    .await
}

fn apply_settings_patch(app: &AppHandle, state: &AppState, patch: serde_json::Value) -> Result<Settings, String> {
    validate_patch_values(&patch)?;
    let mut settings = state.settings.lock().unwrap();
    let mut current = serde_json::to_value(&*settings).map_err(|e| e.to_string())?;
    if let (Some(obj), Some(p)) = (current.as_object_mut(), patch.as_object()) {
        for (k, v) in p {
            // Reject unknown keys instead of silently ignoring them.
            if !obj.contains_key(k) {
                return Err(format!("unknown setting: {k}"));
            }
            obj.insert(k.clone(), v.clone());
        }
    } else {
        return Err("settings patch must be an object".into());
    }
    let mut merged: Settings = serde_json::from_value(current).map_err(|e| e.to_string())?;
    crate::hotkeys::canonicalize(&mut merged);
    // Validate shortcuts before accepting anything, then hot-swap them into the live hook.
    let bindings = crate::hotkeys::Bindings::from_settings(&merged)?;
    let keep_mic = merged.keep_mic_ready();
    let reload_model = settings.selected_speech_model_id != merged.selected_speech_model_id
        || settings.prefer_gpu != merged.prefer_gpu;
    state.save_settings(&merged)?; // persist first: never apply a setting that was not saved
    if let Some(shared) = state.hotkeys.lock().unwrap().as_ref() {
        *shared.write().unwrap() = bindings;
    }
    *settings = merged.clone();
    drop(settings);
    if let Some(handle) = state.mcp_http.lock().unwrap().as_ref() {
        handle.set_allow_writes(merged.mcp_allow_writes);
    }
    state.audio.lock().unwrap().set_keep_open(keep_mic);
    if reload_model {
        crate::dictation::preload_selected_model(app);
    }
    Ok(merged)
}

#[tauri::command]
pub async fn list_models(app: AppHandle) -> Result<Vec<ModelInfo>, String> {
    blocking(move || {
        use tauri::Manager;
        let state = app.state::<AppState>();
        let selected = state.settings.lock().unwrap().selected_speech_model_id.clone();
        Ok(models::describe(&state.model_dir(), selected.as_deref(), &|id| state.facts(id)))
    })
    .await
}

/// Off the UI thread: it checks the model folder and writes SQLite.
#[tauri::command]
pub async fn select_model(app: AppHandle, id: String) -> Result<(), String> {
    blocking(move || {
        use tauri::Manager;
        select_model_blocking(&app, &app.state::<AppState>(), id)
    })
    .await
}

fn select_model_blocking(app: &AppHandle, state: &AppState, id: String) -> Result<(), String> {
    match catalog_entry(&id) {
        Some(entry) if !models::is_installed(&state.model_dir(), entry) => {
            return Err(format!("{} is not installed", entry.name))
        }
        Some(_) => {}
        None if models::user_model(&state.model_dir(), &id).is_some() => {}
        None => return Err(format!("unknown model: {id}")),
    }
    {
        let mut s = state.settings.lock().unwrap();
        let mut next = s.clone();
        next.selected_speech_model_id = Some(id);
        state.save_settings(&next)?;
        *s = next;
    }
    crate::dictation::preload_selected_model(app);
    Ok(())
}

/// Recompute the SHA-256 of an installed model and compare with the pinned value.
#[tauri::command]
pub async fn verify_model(app: AppHandle, id: String) -> Result<bool, String> {
    blocking(move || {
        use tauri::Manager;
        let state = app.state::<AppState>();
        let entry = catalog_entry(&id).ok_or_else(|| {
            "There is no published checksum for a file you added, so it can't be verified.".to_string()
        })?;
        let path = models::model_path(&state.model_dir(), entry);
        let ok = models::has_ggml_magic(&path).unwrap_or(false)
            && models::verify_file(&path, entry.size_bytes, entry.sha256).map_err(|e| e.to_string())?
                == Verify::Ok;
        state.update_facts(&id, |f| f.integrity_verified = ok);
        Ok(ok)
    })
    .await
}

/// Off the UI thread: `asr` stays locked for a whole transcription, model load or benchmark.
#[tauri::command]
pub async fn asr_capabilities(app: AppHandle) -> Result<Capabilities, String> {
    blocking(move || {
        use tauri::Manager;
        Ok(app.state::<AppState>().asr.lock().unwrap().capabilities())
    })
    .await
}

#[tauri::command]
pub async fn get_history(state: State<'_, AppState>) -> Result<Vec<HistoryEntry>, String> {
    let store = state.store.clone();
    blocking(move || store.list_history().map_err(|e| e.to_string())).await
}

#[tauri::command]
pub async fn get_dashboard_summary(
    state: State<'_, AppState>,
    since_iso: String,
    recent_limit: Option<usize>,
) -> Result<crate::storage::db::DashboardSummary, String> {
    let store = state.store.clone();
    let limit = recent_limit.unwrap_or(3).min(20);
    blocking(move || store.dashboard_summary(&since_iso, limit).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub fn delete_history_entry(state: State<AppState>, id: String) -> Result<(), String> {
    match state.store.delete_history(&id) {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!("no such entry: {id}")),
        Err(e) => Err(e.to_string()),
    }
}

#[tauri::command]
pub async fn clear_history(state: State<'_, AppState>) -> Result<usize, String> {
    let store = state.store.clone();
    blocking(move || store.clear_history().map_err(|e| e.to_string())).await
}

/// Write all history to a JSON file in the user's Downloads folder and return its path.
#[tauri::command]
pub async fn export_history(app: AppHandle) -> Result<String, String> {
    blocking(move || {
        use tauri::Manager;
        let state = app.state::<AppState>();
        let entries = state.store.list_history().map_err(|e| e.to_string())?;
        let dir = app.path().download_dir().map_err(|e| e.to_string())?;
        let path = dir.join(format!(
            "voxelle-history-{}.json",
            chrono::Utc::now().format("%Y%m%d-%H%M%S")
        ));
        let json = serde_json::to_string_pretty(&serde_json::json!({
            "format": "voxelle-history",
            "version": 1,
            "exportedAt": chrono::Utc::now().to_rfc3339(),
            "entries": entries,
        }))
        .map_err(|e| e.to_string())?;
        std::fs::write(&path, json).map_err(|e| e.to_string())?;
        Ok(path.display().to_string())
    })
    .await
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageInfo {
    pub persistent: bool,
    pub data_dir: String,
    pub model_dir: String,
}

#[tauri::command]
pub fn storage_info(app: AppHandle, state: State<AppState>) -> StorageInfo {
    use tauri::Manager;
    StorageInfo {
        persistent: state.storage_persistent,
        data_dir: app
            .path()
            .app_data_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        model_dir: state.model_dir().display().to_string(),
    }
}

#[tauri::command]
pub async fn list_input_devices(app: AppHandle) -> Result<Vec<InputDevice>, String> {
    blocking(move || {
        use tauri::Manager;
        let state = app.state::<AppState>();
        let devices = state.audio.lock().unwrap().list_input_devices();
        devices.map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub fn copy_text(text: String) -> Result<(), String> {
    crate::insert::copy_text(&text)
}

/// Store a user correction as the edited version. The raw transcript is never modified.
#[tauri::command]
pub fn set_history_edit(
    state: State<AppState>,
    id: String,
    edited_text: Option<String>,
) -> Result<HistoryEntry, String> {
    let raw = state
        .store
        .get_history_entry(&id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no such entry: {id}"))?
        .raw_transcript;
    let edited = edited_text.filter(|t| !t.trim().is_empty() && *t != raw);
    state
        .store
        .set_edit(&id, edited.as_deref())
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no such entry: {id}"))
}

#[tauri::command]
pub fn get_model_dir(state: State<AppState>) -> String {
    state.model_dir().display().to_string()
}

fn open_folder_in_os(dir: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    let program = "explorer";
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(all(unix, not(target_os = "macos")))]
    let program = "xdg-open";
    std::process::Command::new(program)
        .arg(dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Show the model folder in the system file manager (so the user can add or remove model files).
/// The path comes from app state, never from the renderer.
#[tauri::command]
pub fn open_model_folder(state: State<AppState>) -> Result<(), String> {
    open_folder_in_os(&state.model_dir())
}

/// Record the next shortcut the user presses (see hotkeys::begin_capture); results arrive as
/// `shortcut_capture` events. Saving is a separate `update_settings` call.
#[tauri::command]
pub fn start_shortcut_capture(app: AppHandle, role: crate::hotkeys::Role) -> Result<(), String> {
    crate::hotkeys::begin_capture(&app, role)
}

#[tauri::command]
pub fn cancel_shortcut_capture() {
    crate::hotkeys::end_capture();
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub id: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
}

/// Consented in-app catalog model download through the single network module (`core/net`), with
/// GGML magic check and pinned SHA-256 verification before activating.
#[tauri::command]
pub async fn download_model(app: AppHandle, id: String, consent: bool) -> Result<(), String> {
    if !consent {
        return Err("Explicit download consent is required.".into());
    }
    blocking(move || {
        use std::sync::atomic::Ordering;
        use tauri::{Emitter, Manager};
        let state = app.state::<AppState>();
        let entry = catalog_entry(&id).ok_or_else(|| format!("Unknown catalog model: {id}"))?;
        if state
            .download_active
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("Another model is already downloading. Wait for it to finish or cancel it.".into());
        }
        struct ActiveGuard<'a>(&'a std::sync::atomic::AtomicBool);
        impl Drop for ActiveGuard<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        let _active = ActiveGuard(&state.download_active);
        let dest = models::model_path(&state.model_dir(), entry);
        let url = format!("{}{}", models::MODEL_SOURCE_BASE, entry.file_name);
        state.download_cancel.store(false, Ordering::SeqCst);
        let mut last_emit = std::time::Instant::now();
        let sha = crate::net::download_file_verified(
            false,
            &url,
            &dest,
            Some(entry.size_bytes),
            Some(entry.sha256),
            entry.size_bytes.saturating_add(1024),
            &state.download_cancel,
            &mut |downloaded, total| {
                if last_emit.elapsed() >= std::time::Duration::from_millis(120)
                    || total.is_some_and(|t| downloaded >= t)
                {
                    last_emit = std::time::Instant::now();
                    let _ = app.emit(
                        "model_download_progress",
                        DownloadProgress {
                            id: id.clone(),
                            downloaded_bytes: downloaded,
                            total_bytes: total.or(Some(entry.size_bytes)),
                        },
                    );
                }
            },
        )
        .map_err(|e| e.to_string())?;
        if !models::has_ggml_magic(&dest).unwrap_or(false) {
            let _ = std::fs::remove_file(&dest);
            return Err("Downloaded file is not a valid GGML model.".into());
        }
        let ok = sha.eq_ignore_ascii_case(entry.sha256);
        state.update_facts(&id, |f| f.integrity_verified = ok);
        Ok(())
    })
    .await
}

#[tauri::command]
pub fn cancel_model_download(state: State<AppState>) {
    state.download_cancel.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// Lock order is always `asr` before `settings` (model loading reads the model folder from
/// settings while holding `asr`), so this never holds `settings` while waiting for `asr`. It runs
/// off the UI thread because `asr` can be busy for a whole transcription or benchmark.
#[tauri::command]
pub async fn remove_model(app: AppHandle, id: String) -> Result<(), String> {
    blocking(move || {
        use tauri::Manager;
        let state = app.state::<AppState>();
        let was_selected = {
            let mut s = state.settings.lock().unwrap();
            let selected = s.selected_speech_model_id.as_deref() == Some(id.as_str());
            if selected {
                s.selected_speech_model_id = None;
                state.save_settings(&s)?;
            }
            selected
        };
        if was_selected {
            state.asr.lock().unwrap().unload();
        }
        models::remove_model_file(&state.model_dir(), &id)?;
        // A file dropped in later under the same name must be verified again before loading.
        state.update_facts(&id, |f| f.integrity_verified = false);
        Ok(())
    })
    .await
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkEntry {
    pub id: String,
    pub name: String,
    pub rtf: f32,
    pub backend: String,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkReport {
    pub results: Vec<BenchmarkEntry>,
    pub recommended_id: Option<String>,
}

/// Short per-machine benchmark across installed catalog/user models using a 2-second synthetic
/// tone, updating `model_facts` and returning the recommended model under the 1.0 s target.
#[tauri::command]
pub async fn benchmark_models(app: AppHandle) -> Result<BenchmarkReport, String> {
    blocking(move || {
        use tauri::Manager;
        let state = app.state::<AppState>();
        let dir = state.model_dir();
        let (use_gpu, selected_before) = {
            let s = state.settings.lock().unwrap();
            (s.prefer_gpu, s.selected_speech_model_id.clone())
        };
        let installed: Vec<ModelInfo> = models::describe(&dir, selected_before.as_deref(), &|id| state.facts(id))
            .into_iter()
            .filter(|m| m.installed)
            .collect();
        if installed.is_empty() {
            return Err("No speech models installed to benchmark.".into());
        }
        // 2 seconds of low-level synthetic speech-band tone (avoids whisper silent-fallback loops).
        let pcm: Vec<f32> = (0..(crate::audio::ASR_SAMPLE_RATE as usize * 2))
            .map(|i| {
                let t = i as f32 / crate::audio::ASR_SAMPLE_RATE as f32;
                0.04 * (2.0 * std::f32::consts::PI * 220.0 * t).sin()
            })
            .collect();

        let mut results = Vec::new();
        let mut asr = state.asr.lock().unwrap();
        for m in &installed {
            // Same format + checksum gate as dictation before the native loader sees the file.
            if crate::dictation::ensure_model_loaded(&state, asr.as_mut(), Some(&m.id), use_gpu).is_err() {
                continue;
            }
            let gpu = asr.capabilities().gpu_active;
            let backend = match crate::asr::GPU_BACKEND {
                Some(api) if gpu => format!("GPU ({api})"),
                _ if gpu => "GPU".to_string(),
                _ => "CPU".to_string(),
            };
            let t = std::time::Instant::now();
            if asr
                .transcribe(&pcm, Some("en"), &crate::asr::CancelToken::default())
                .is_ok()
            {
                let elapsed_ms = t.elapsed().as_millis() as u64;
                let rtf = elapsed_ms as f32 / 2000.0;
                state.update_facts(&m.id, |f| {
                    f.measured_rtf = Some(rtf);
                    f.measured_backend = Some(backend.clone());
                });
                results.push(BenchmarkEntry {
                    id: m.id.clone(),
                    name: m.name.clone(),
                    rtf,
                    backend,
                    elapsed_ms,
                });
            }
        }
        // Restore previously selected model so the user's choice stays warm.
        if let Some(prev) = selected_before.as_deref() {
            let _ = crate::dictation::ensure_model_loaded(&state, asr.as_mut(), Some(prev), use_gpu);
        }
        let installed_ids: Vec<&str> = results.iter().map(|r| r.id.as_str()).collect();
        let recommended_id = models::recommend(&installed_ids, |id| {
            results
                .iter()
                .find(|r| r.id == id)
                .map(|r| (r.rtf * 5000.0).round() as u32)
        })
        .map(str::to_string);
        if !results.is_empty() {
            // This machine is measured again, so a "hardware changed" notice has done its job.
            let _ = crate::hardware::dismiss(&state.store);
        }
        Ok(BenchmarkReport {
            results,
            recommended_id,
        })
    })
    .await
}

#[tauri::command]
pub async fn llm_health(app: AppHandle) -> Result<crate::llm::LlmHealth, String> {
    blocking(move || {
        use tauri::Manager;
        let state = app.state::<AppState>();
        let cfg = crate::llm::LlmConfig::from_settings(&state.settings.lock().unwrap());
        let provider = crate::llm::HttpLlmProvider::new(cfg).map_err(|e| e.to_string())?;
        Ok(provider.health_check())
    })
    .await
}

#[tauri::command]
pub async fn run_cleanup(
    app: AppHandle,
    history_id: Option<String>,
    text: String,
    action: String,
) -> Result<crate::llm::CleanupResult, String> {
    blocking(move || {
        use tauri::Manager;
        let state = app.state::<AppState>();
        let parsed = crate::llm::CleanupAction::parse(&action)?;
        let (cfg, prompt, save_ai_edits) = {
            let s = state.settings.lock().unwrap();
            (
                crate::llm::LlmConfig::from_settings(&s),
                s.cleanup_prompt.clone(),
                s.save_ai_edits_in_history,
            )
        };
        state.llm_cancel.reset();
        let provider = crate::llm::HttpLlmProvider::new(cfg).map_err(|e| e.to_string())?;
        if let (true, Some(hid)) = (save_ai_edits, history_id.as_deref()) {
            let (res, _) = crate::llm::cleanup_history_entry(
                &state.store,
                &provider,
                hid,
                &text,
                parsed,
                &prompt,
                &state.llm_cancel,
            )
            .map_err(|e| e.to_string())?;
            Ok(res)
        } else {
            crate::llm::run_cleanup(&provider, parsed, &text, &prompt, &state.llm_cancel)
                .map_err(|e| e.to_string())
        }
    })
    .await
}

#[tauri::command]
pub fn cancel_llm(state: State<AppState>) {
    state.llm_cancel.cancel();
}

#[tauri::command]
pub async fn start_translation(app: AppHandle) -> Result<(), String> {
    blocking(move || crate::dictation::start_mode(&app, crate::app_state::SessionMode::Translate)).await
}

#[tauri::command]
pub async fn translate_text(
    app: AppHandle,
    text: String,
    source_lang: String,
    target_lang: String,
) -> Result<crate::translate::TranslationOutput, String> {
    blocking(move || {
        use tauri::Manager;
        let state = app.state::<AppState>();
        let cfg = crate::llm::LlmConfig::from_settings(&state.settings.lock().unwrap());
        state.llm_cancel.reset();
        let provider = crate::llm::HttpLlmProvider::new(cfg).map_err(|e| e.to_string())?;
        crate::translate::translate_text_with(&provider, &text, &source_lang, &target_lang, &state.llm_cancel)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn vocab_report(state: State<'_, AppState>) -> Result<crate::vocab::SpeechCoachReport, String> {
    let store = state.store.clone();
    blocking(move || {
        let entries = store.list_history_for_vocab().map_err(|e| e.to_string())?;
        Ok(crate::vocab::analyze_history(&entries))
    }).await
}

#[tauri::command]
pub async fn vocab_list(
    state: State<'_, AppState>,
    status: Option<String>,
) -> Result<Vec<crate::storage::db::VocabWord>, String> {
    let store = state.store.clone();
    blocking(move || store.list_vocab_words(status.as_deref()).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub async fn vocab_discover(app: AppHandle) -> Result<Vec<crate::storage::db::VocabWord>, String> {
    blocking(move || {
        use tauri::Manager;
        let state = app.state::<AppState>();
        let (paused, register, llm_cfg) = {
            let s = state.settings.lock().unwrap();
            (
                s.vocab_paused,
                s.vocab_register.clone(),
                crate::llm::LlmConfig::from_settings(&s),
            )
        };
        let dict_dir = state.model_dir().join("dictionaries");
        if paused {
            return Err("Word Coach analysis is paused.".into());
        }
        let lex = crate::vocab::Lexicon::load(Some(&dict_dir));
        let provider = if !llm_cfg.model.trim().is_empty() {
            crate::llm::HttpLlmProvider::new(llm_cfg).ok()
        } else {
            None
        };
        state.llm_cancel.reset();
        crate::vocab::discover_words(
            &state.store,
            &lex,
            &register,
            provider.as_ref().map(|p| p as &dyn crate::llm::LlmProvider),
            &state.llm_cancel,
        )
    })
    .await
}

#[tauri::command]
pub fn vocab_set_status(state: State<AppState>, word: String, status: String) -> Result<bool, String> {
    let inc = status == "practiced";
    state
        .store
        .set_vocab_status(&word, &status, inc)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn vocab_delete_profile(state: State<'_, AppState>) -> Result<usize, String> {
    let store = state.store.clone();
    blocking(move || store.delete_vocab_profile().map_err(|e| e.to_string())).await
}

#[tauri::command]
pub async fn vocab_dictionaries() -> Result<Vec<crate::vocab::DictionaryFile>, String> {
    blocking(|| Ok(crate::vocab::Lexicon::builtin_dictionaries())).await
}

#[tauri::command]
pub fn open_dictionary_folder(state: State<AppState>) -> Result<(), String> {
    open_folder_in_os(&state.model_dir().join("dictionaries"))
}

#[tauri::command]
pub async fn start_assistant_voice(app: AppHandle) -> Result<(), String> {
    blocking(move || crate::dictation::start_mode(&app, crate::app_state::SessionMode::Assistant)).await
}

#[tauri::command]
pub async fn run_assistant(
    app: AppHandle,
    prompt: String,
    selected_context: Option<String>,
    approved_tool: Option<String>,
    approved_args: Option<serde_json::Value>,
    approval_token: Option<String>,
) -> Result<crate::assistant::AssistantReply, String> {
    blocking(move || {
        use tauri::Manager;
        let state = app.state::<AppState>();
        let (cfg, approved_folders) = {
            let s = state.settings.lock().unwrap();
            (crate::llm::LlmConfig::from_settings(&s), s.approved_folders.clone())
        };
        state.llm_cancel.reset();
        let provider = crate::llm::HttpLlmProvider::new(cfg).map_err(|e| e.to_string())?;
        let ctx = crate::assistant::ToolContext {
            store: &state.store,
            approved_folders: &approved_folders,
            forbidden_roots: &state.forbidden_roots,
        };
        let approved_call = match (approved_tool.as_deref(), approved_args.as_ref(), approval_token.as_deref()) {
            (Some(t), Some(a), Some(tok)) => Some((t, a, tok)),
            _ => None,
        };
        crate::assistant::run_assistant_turn(
            &provider,
            &state.policy,
            &ctx,
            &prompt,
            selected_context.as_deref(),
            approved_call,
            &state.llm_cancel,
        )
    })
    .await
}

#[tauri::command]
pub async fn insert_assistant_text(app: AppHandle, text: String) -> Result<crate::insert::InsertResult, String> {
    blocking(move || {
        use tauri::Manager;
        let state = app.state::<AppState>();
        let sanitized = crate::insert::sanitize_for_insertion(&text);
        let result = state.inserter.lock().unwrap().insert(&sanitized);
        Ok(result)
    })
    .await
}

#[cfg(windows)]
fn open_windows_picker(owner_raw: Option<isize>, folders: bool) -> Result<Vec<String>, String> {
    use windows::core::{HSTRING, HRESULT};
    use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST,
        FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
    };

    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if init.is_err() {
            return Err(format!("Could not initialize file picker: {init:?}"));
        }
        let result = (|| -> Result<Vec<String>, String> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
            let mut opts = dialog.GetOptions().map_err(|e| e.to_string())?;
            opts |= FOS_FORCEFILESYSTEM | FOS_ALLOWMULTISELECT | FOS_PATHMUSTEXIST;
            if folders {
                opts |= FOS_PICKFOLDERS;
            } else {
                opts |= FOS_FILEMUSTEXIST;
            }
            dialog.SetOptions(opts).map_err(|e| e.to_string())?;
            let title = HSTRING::from(if folders {
                "Select folders to approve for Assistant"
            } else {
                "Select files to approve for Assistant"
            });
            dialog.SetTitle(&title).map_err(|e| e.to_string())?;

            let owner = owner_raw.map(|raw| HWND(raw as *mut core::ffi::c_void));
            if let Err(err) = dialog.Show(owner) {
                if err.code() == HRESULT::from_win32(ERROR_CANCELLED.0) {
                    return Ok(Vec::new());
                }
                return Err(err.to_string());
            }

            let items = dialog.GetResults().map_err(|e| e.to_string())?;
            let count = items.GetCount().map_err(|e| e.to_string())?;
            let mut paths = Vec::with_capacity(count as usize);
            for i in 0..count {
                let item = items.GetItemAt(i).map_err(|e| e.to_string())?;
                let pwstr = item
                    .GetDisplayName(SIGDN_FILESYSPATH)
                    .map_err(|e| e.to_string())?;
                let text = pwstr.to_string();
                CoTaskMemFree(Some(pwstr.0.cast()));
                if let Ok(path) = text {
                    if !path.is_empty() {
                        paths.push(path);
                    }
                }
            }
            Ok(paths)
        })();
        CoUninitialize();
        result
    }
}

/// Validate a folder or file path before adding it to `approved_folders`.
#[tauri::command]
pub async fn validate_approved_path(state: State<'_, AppState>, path: String) -> Result<String, String> {
    let forbidden = state.forbidden_roots.clone();
    blocking(move || crate::policy::validate_approved_entry(&path, &forbidden)).await
}

/// Open the native file manager dialog to pick one or more folders or files for Assistant access.
#[tauri::command]
pub async fn pick_approved_paths(app: AppHandle, folders: bool) -> Result<Vec<String>, String> {
    #[cfg(windows)]
    {
        use tauri::Manager;
        let owner_raw = app
            .get_webview_window("main")
            .and_then(|w| w.hwnd().ok())
            .map(|h| h.0 as isize);
        let forbidden = app.state::<AppState>().forbidden_roots.clone();
        let picked = blocking(move || {
            // Run on a dedicated STA thread so IFileOpenDialog always gets apartment-threaded COM.
            std::thread::spawn(move || open_windows_picker(owner_raw, folders))
                .join()
                .map_err(|_| "File picker thread panicked".to_string())?
        })
        .await?;
        let mut valid = Vec::with_capacity(picked.len());
        let mut skipped = 0usize;
        for p in picked {
            match crate::policy::validate_approved_entry(&p, &forbidden) {
                Ok(clean) => valid.push(clean),
                Err(_) => skipped += 1,
            }
        }
        if valid.is_empty() && skipped > 0 {
            return Err("Selected path(s) are sensitive or app-internal and cannot be approved.".into());
        }
        Ok(valid)
    }
    #[cfg(not(windows))]
    {
        let _ = (app, folders);
        Err("File Explorer picker is currently available on Windows; enter or paste a path instead.".into())
    }
}

#[tauri::command]
pub fn list_audit_log(state: State<AppState>) -> Result<Vec<crate::storage::db::AuditRecord>, String> {
    state.store.list_audit_log(50).map_err(|e| e.to_string())
}

fn build_mcp_status(state: &AppState) -> crate::mcp::McpStatus {
    let settings = state.settings.lock().unwrap().clone();
    let guard = state.mcp_http.lock().unwrap();
    let (running, port) = match guard.as_ref() {
        Some(h) => (true, h.port),
        None => (
            false,
            if settings.mcp_http_port == 0 {
                crate::mcp::DEFAULT_MCP_PORT
            } else {
                settings.mcp_http_port
            },
        ),
    };
    let token = crate::mcp::get_or_create_token(&state.store);
    crate::mcp::McpStatus {
        running,
        port,
        endpoint: format!("http://127.0.0.1:{port}/mcp"),
        token,
        allow_writes: settings.mcp_allow_writes,
    }
}

#[tauri::command]
pub fn mcp_status(state: State<AppState>) -> crate::mcp::McpStatus {
    build_mcp_status(&state)
}

#[tauri::command]
pub async fn mcp_start_http(app: AppHandle, port: Option<u16>) -> Result<crate::mcp::McpStatus, String> {
    // Off the UI thread: binds a socket and joins the previous server thread.
    blocking(move || {
        use tauri::Manager;
        mcp_start_http_blocking(&app.state::<AppState>(), port)
    })
    .await
}

fn mcp_start_http_blocking(state: &AppState, port: Option<u16>) -> Result<crate::mcp::McpStatus, String> {
    let mut settings = {
        let s = state.settings.lock().unwrap().clone();
        s
    };
    let target_port = port.unwrap_or_else(|| {
        if settings.mcp_http_port == 0 {
            crate::mcp::DEFAULT_MCP_PORT
        } else {
            settings.mcp_http_port
        }
    });
    if target_port < 1024 {
        return Err("MCP HTTP port must be 1024 or higher (unprivileged port)".into());
    }
    let prev = state.mcp_http.lock().unwrap().take();
    if let Some(mut prev) = prev {
        prev.stop();
    }
    let handle = crate::mcp::start_http(
        target_port,
        state.store.clone(),
        std::sync::Arc::clone(&state.policy),
        settings.mcp_allow_writes,
    )?;
    settings.mcp_http_enabled = true;
    settings.mcp_http_port = handle.port;
    state.save_settings(&settings)?;
    *state.settings.lock().unwrap() = settings;
    *state.mcp_http.lock().unwrap() = Some(handle);
    Ok(build_mcp_status(state))
}

#[tauri::command]
pub async fn mcp_stop_http(app: AppHandle) -> Result<crate::mcp::McpStatus, String> {
    blocking(move || {
        use tauri::Manager;
        let state = app.state::<AppState>();
        let prev = state.mcp_http.lock().unwrap().take();
        if let Some(mut prev) = prev {
            prev.stop();
        }
        let mut settings = state.settings.lock().unwrap().clone();
        settings.mcp_http_enabled = false;
        state.save_settings(&settings)?;
        *state.settings.lock().unwrap() = settings;
        Ok(build_mcp_status(&state))
    })
    .await
}

#[tauri::command]
pub async fn mcp_regenerate_token(app: AppHandle) -> Result<crate::mcp::McpStatus, String> {
    blocking(move || {
        use tauri::Manager;
        let state = app.state::<AppState>();
        crate::mcp::regenerate_token(&state.store)?;
        Ok(build_mcp_status(&state))
    })
    .await
}


#[tauri::command]
pub fn list_snippets(state: State<AppState>) -> Result<Vec<crate::storage::db::Snippet>, String> {
    state.store.list_snippets().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn upsert_snippet(
    state: State<AppState>,
    id: Option<String>,
    trigger: String,
    expansion: String,
    enabled: bool,
) -> Result<crate::storage::db::Snippet, String> {
    state
        .store
        .upsert_snippet(id.as_deref(), &trigger, &expansion, enabled)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_snippet(state: State<AppState>, id: String) -> Result<bool, String> {
    state.store.delete_snippet(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_dictionary_entries(
    state: State<AppState>,
) -> Result<Vec<crate::storage::db::DictionaryEntry>, String> {
    state
        .store
        .list_dictionary_entries()
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn upsert_dictionary_entry(
    state: State<AppState>,
    id: Option<String>,
    spoken: String,
    term: String,
    enabled: bool,
) -> Result<crate::storage::db::DictionaryEntry, String> {
    state
        .store
        .upsert_dictionary_entry(id.as_deref(), &spoken, &term, enabled)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_dictionary_entry(state: State<AppState>, id: String) -> Result<bool, String> {
    state
        .store
        .delete_dictionary_entry(&id)
        .map_err(|e| e.to_string())
}

/// Whether Voxelle starts at sign-in, read from the OS each time (Task Manager can change it).
#[tauri::command]
pub fn get_autostart() -> crate::autostart::AutostartStatus {
    crate::autostart::status()
}

#[tauri::command]
pub async fn set_autostart(enabled: bool) -> Result<crate::autostart::AutostartStatus, String> {
    blocking(move || crate::autostart::set(enabled)).await
}

/// Off the UI thread: the first GPU lookup initializes the graphics driver.
#[tauri::command]
pub async fn hardware_status(app: AppHandle) -> Result<crate::hardware::HardwareStatus, String> {
    blocking(move || {
        use tauri::Manager;
        Ok(crate::hardware::status(&app.state::<AppState>()))
    })
    .await
}

#[tauri::command]
pub fn dismiss_hardware_notice(state: State<AppState>) -> Result<(), String> {
    crate::hardware::dismiss(&state.store)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn settings_patch_rejects_values_the_core_would_ignore() {
        for ok in ["off", "light", "full", "concise", "professional", "casual"] {
            assert!(validate_patch_values(&json!({ "aiCleanupMode": ok })).is_ok(), "{ok}");
        }
        for reg in VOCAB_REGISTERS {
            assert!(validate_patch_values(&json!({ "vocabRegister": reg })).is_ok(), "{reg}");
        }
        assert!(validate_patch_values(&json!({ "aiCleanupMode": "polish" })).is_err());
        assert!(validate_patch_values(&json!({ "aiCleanupMode": 1 })).is_err());
        assert!(validate_patch_values(&json!({ "vocabRegister": "poetic" })).is_err());
        assert!(validate_patch_values(&json!({ "mcpHttpPort": 80 })).is_err());
        assert!(validate_patch_values(&json!({ "mcpHttpPort": 3847 })).is_ok());
        assert!(validate_patch_values(&json!({ "mcpHttpPort": 0 })).is_ok());
        assert!(validate_patch_values(&json!({ "language": "en" })).is_ok());
    }
}
