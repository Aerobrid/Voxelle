//! Voxelle core library: everything the desktop app runs, reusable from tools and tests.

pub mod app_state;
pub mod asr;
pub mod assistant;
pub mod audio;
pub mod autostart;
pub mod commands;
pub mod dictation;
pub mod hardware;
pub mod hotkeys;
pub mod insert;
pub mod llm;
pub mod mcp;
pub mod models;
pub mod net;
pub mod overlay;
pub mod policy;
pub mod postprocess;
pub mod session;
pub mod storage;
pub mod translate;
pub mod tray;
pub mod vocab;
#[cfg(windows)]
pub mod winreg;

use tauri::{Emitter, Manager};

use app_state::AppState;

fn platform_inserter() -> Box<dyn insert::TextInserter> {
    #[cfg(windows)]
    return Box::new(insert::WindowsInserter::new());
    #[cfg(not(windows))]
    return Box::new(insert::UnsupportedInserter);
}

/// First run: with no model chosen, pick the recommended installed one for this build (P0 §0.2).
fn select_default_model(state: &AppState) {
    let dir = state.model_dir();
    let has_gpu = !asr::gpu_devices().is_empty();
    let mut settings = state.settings.lock().unwrap();
    if settings.selected_speech_model_id.is_some() {
        return;
    }
    let installed: Vec<&str> = models::CATALOG
        .iter()
        .filter(|e| models::is_installed(&dir, e))
        .map(|e| e.id)
        .collect();
    let gpu = settings.prefer_gpu && has_gpu;
    if let Some(id) = models::recommend(&installed, |id| models::reference_p50_ms(id, gpu)) {
        settings.selected_speech_model_id = Some(id.to_string());
        let _ = state.save_settings(&settings);
    }
}

pub fn run() {
    tauri::Builder::default()
        // Must be first: a second launch hands over to the running instance and exits.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // A sign-in launch while already running (e.g. a second startup entry) stays quiet.
            if !args.iter().any(|a| a == autostart::LAUNCH_ARG) {
                tray::show_main(app);
            }
        }))
        .setup(|app| {
            let model_dir = app.path().app_local_data_dir()?.join("models");
            std::fs::create_dir_all(&model_dir)?;
            let db_path = app.path().app_data_dir().ok().map(|d| d.join("voxelle.db"));
            app.manage(AppState::new(model_dir, platform_inserter(), db_path));
            let state = app.state::<AppState>();
            state.apply_retention();
            // Off the setup thread: finding GPUs initializes the Vulkan driver (can take a while).
            let startup = app.handle().clone();
            std::thread::spawn(move || {
                let state = startup.state::<AppState>();
                if let Some(change) = hardware::check_at_startup(&state) {
                    let _ = startup.emit("hardware_changed", change);
                }
                select_default_model(&state);
                dictation::preload_selected_model(&startup);
            });
            let notify_app = app.handle().clone();
            audio::watch_device_changes(move || {
                let _ = notify_app.emit("audio_devices_changed", ());
            });
            let bindings = hotkeys::Bindings::from_settings(&state.settings.lock().unwrap())
                .unwrap_or_default();
            let tray_ok = match tray::create(app.handle()) {
                Ok(()) => true,
                Err(e) => {
                    eprintln!("[voxelle] tray icon unavailable: {e}");
                    false
                }
            };
            // The window is created hidden. A sign-in launch stays in the tray, unless there is
            // no tray icon to reopen it from.
            if !autostart::launched_at_login() || !tray_ok {
                tray::show_main(app.handle());
            }
            if let Err(e) = overlay::create(app.handle()) {
                eprintln!("[voxelle] recording indicator unavailable: {e}");
            }
            match hotkeys::start(app.handle(), bindings) {
                Ok(shared) => *state.hotkeys.lock().unwrap() = Some(shared),
                // Dictation still works from the window; the UI shows shortcuts as unavailable.
                Err(e) => eprintln!("[voxelle] global shortcuts unavailable: {e}"),
            }
            {
                let s = state.settings.lock().unwrap().clone();
                if s.mcp_http_enabled {
                    let port = if s.mcp_http_port == 0 {
                        mcp::DEFAULT_MCP_PORT
                    } else {
                        s.mcp_http_port
                    };
                    match mcp::start_http(
                        port,
                        state.store.clone(),
                        std::sync::Arc::clone(&state.policy),
                        s.mcp_allow_writes,
                    ) {
                        Ok(handle) => *state.mcp_http.lock().unwrap() = Some(handle),
                        Err(e) => eprintln!("[voxelle] MCP HTTP server unavailable: {e}"),
                    }
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_session_snapshot,
            commands::start_dictation,
            commands::stop_dictation,
            commands::cancel_dictation,
            commands::get_settings,
            commands::update_settings,
            commands::list_models,
            commands::select_model,
            commands::verify_model,
            commands::asr_capabilities,
            commands::get_history,
            commands::get_dashboard_summary,
            commands::delete_history_entry,
            commands::clear_history,
            commands::list_input_devices,
            commands::copy_text,
            commands::set_history_edit,
            commands::get_model_dir,
            commands::open_model_folder,
            commands::export_history,
            commands::storage_info,
            commands::start_shortcut_capture,
            commands::cancel_shortcut_capture,
            commands::download_model,
            commands::cancel_model_download,
            commands::remove_model,
            commands::benchmark_models,
            commands::llm_health,
            commands::run_cleanup,
            commands::cancel_llm,
            commands::start_translation,
            commands::translate_text,
            commands::vocab_report,
            commands::vocab_list,
            commands::vocab_discover,
            commands::vocab_set_status,
            commands::vocab_delete_profile,
            commands::vocab_dictionaries,
            commands::open_dictionary_folder,
            commands::start_assistant_voice,
            commands::run_assistant,
            commands::insert_assistant_text,
            commands::validate_approved_path,
            commands::pick_approved_paths,
            commands::list_audit_log,
            commands::mcp_status,
            commands::mcp_start_http,
            commands::mcp_stop_http,
            commands::mcp_regenerate_token,
            commands::list_snippets,
            commands::upsert_snippet,
            commands::delete_snippet,
            commands::list_dictionary_entries,
            commands::upsert_dictionary_entry,
            commands::delete_dictionary_entry,
            commands::get_autostart,
            commands::set_autostart,
            commands::hardware_status,
            commands::dismiss_hardware_notice,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Voxelle");
}
