//! Shared, thread-safe application state managed by Tauri. Backends are trait objects so engines
//! and platform adapters swap without touching the dictation controller or command layer.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex};

use crate::asr::{CancelToken, SpeechBackend, WhisperBackend};
use crate::audio::{AudioCapture, CpalCapture};
use crate::insert::TextInserter;
use crate::models::{self, ModelRuntimeFacts};
use crate::session::Session;
use crate::storage::{db::file_stamp, Settings, Store};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SessionMode {
    #[default]
    Dictation,
    Translate,
    Assistant,
}

pub struct AppState {
    pub session: Mutex<Session>,
    pub session_mode: Mutex<SessionMode>,
    /// In-memory copy of the persisted settings (written through to `store` on every change).
    pub settings: Mutex<Settings>,
    pub store: Store,
    /// False when the database could not be opened and we fell back to memory (shown in the UI).
    pub storage_persistent: bool,
    /// Default model directory (app local data); `settings.model_dir` overrides it.
    pub default_model_dir: PathBuf,
    pub model_facts: Mutex<HashMap<String, ModelRuntimeFacts>>,
    pub audio: Mutex<Box<dyn AudioCapture>>,
    pub asr: Mutex<Box<dyn SpeechBackend>>,
    /// Cancels in-flight transcription without taking the `asr` lock.
    pub asr_cancel: CancelToken,
    pub inserter: Mutex<Box<dyn TextInserter>>,
    pub id_counter: AtomicU64,
    /// Recording or processing. Lock-free so the keyboard hook can read it without blocking.
    pub session_active: AtomicBool,
    /// Live hotkey bindings (set once the hook is installed); settings updates swap them.
    pub hotkeys: Mutex<Option<crate::hotkeys::SharedBindings>>,
    pub last_start_latency_ms: AtomicU64,
    pub last_mic_was_ready: AtomicBool,
    pub download_cancel: AtomicBool,
    /// One download at a time: two would share `download_cancel` and could write the same file.
    pub download_active: AtomicBool,
    pub llm_cancel: CancelToken,
    pub policy: Arc<crate::policy::PolicyEngine>,
    pub forbidden_roots: Vec<PathBuf>,
    pub mcp_http: Mutex<Option<crate::mcp::McpHttpHandle>>,
}

impl AppState {
    pub fn new(default_model_dir: PathBuf, inserter: Box<dyn TextInserter>, db_path: Option<PathBuf>) -> Self {
        let (store, storage_persistent) = match db_path.as_deref().map(Store::open) {
            Some(Ok(s)) => (s, true),
            other => {
                if let Some(Err(e)) = other {
                    eprintln!("[voxelle] database unavailable, using memory only: {e}");
                }
                (Store::open_in_memory().expect("in-memory sqlite"), false)
            }
        };
        let mut settings = store.load_settings().ok().flatten().unwrap_or_default();
        crate::hotkeys::canonicalize(&mut settings);
        let repaired = crate::hotkeys::repair(&mut settings);
        if !repaired.is_empty() {
            eprintln!("[voxelle] reset shortcuts that are no longer allowed: {}", repaired.join("; "));
            if let Err(e) = store.save_settings(&settings) {
                eprintln!("[voxelle] could not save the repaired shortcuts: {e}");
            }
        }
        let keep_mic = settings.keep_mic_ready();
        let model_dir = settings.model_dir.clone().map(PathBuf::from).unwrap_or_else(|| default_model_dir.clone());

        // A past SHA-256 check still counts only if the file is byte-for-byte the same size and
        // has not been modified since; otherwise it is re-verified before the next load.
        let mut facts = HashMap::new();
        for (id, stamp, mut f) in store.load_model_facts().unwrap_or_default() {
            if let Some(entry) = models::catalog_entry(&id) {
                f.integrity_verified = stamp.is_some() && stamp == file_stamp(&models::model_path(&model_dir, entry));
            }
            facts.insert(id, f);
        }

        let mut forbidden_roots = vec![default_model_dir.clone()];
        if let Some(p) = db_path.as_ref().and_then(|d| d.parent()) {
            forbidden_roots.push(p.to_path_buf());
        }

        Self {
            session: Mutex::new(Session::new()),
            session_mode: Mutex::new(SessionMode::Dictation),
            settings: Mutex::new(settings),
            store,
            storage_persistent,
            default_model_dir,
            model_facts: Mutex::new(facts),
            audio: Mutex::new({
                let mut capture: Box<dyn AudioCapture> = Box::new(CpalCapture::new());
                capture.set_keep_open(keep_mic);
                capture
            }),
            asr: Mutex::new(Box::new(WhisperBackend::new())),
            asr_cancel: CancelToken::default(),
            inserter: Mutex::new(inserter),
            id_counter: AtomicU64::new(1),
            session_active: AtomicBool::new(false),
            hotkeys: Mutex::new(None),
            last_start_latency_ms: AtomicU64::new(0),
            last_mic_was_ready: AtomicBool::new(false),
            download_cancel: AtomicBool::new(false),
            download_active: AtomicBool::new(false),
            llm_cancel: CancelToken::default(),
            policy: Arc::new(crate::policy::PolicyEngine::new()),
            forbidden_roots,
            mcp_http: Mutex::new(None),
        }
    }

    pub fn model_dir(&self) -> PathBuf {
        self.settings
            .lock()
            .unwrap()
            .model_dir
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.default_model_dir.clone())
    }

    pub fn facts(&self, id: &str) -> ModelRuntimeFacts {
        self.model_facts
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .unwrap_or_default()
    }

    /// Update one model's facts in memory and persist them (with the file stamp if verified).
    pub fn update_facts(&self, id: &str, f: impl FnOnce(&mut ModelRuntimeFacts)) {
        let snapshot = {
            let mut all = self.model_facts.lock().unwrap();
            let entry = all.entry(id.to_string()).or_default();
            f(entry);
            entry.clone()
        };
        let stamp = if snapshot.integrity_verified {
            models::catalog_entry(id).and_then(|e| file_stamp(&models::model_path(&self.model_dir(), e)))
        } else {
            None
        };
        if let Err(e) = self.store.save_model_facts(id, stamp, &snapshot) {
            eprintln!("[voxelle] could not save model facts: {e}");
        }
    }

    /// Forget every model's measured speed (they were taken on hardware that is gone).
    pub fn clear_speed_measurements(&self) {
        let ids: Vec<String> = self.model_facts.lock().unwrap().keys().cloned().collect();
        for id in ids {
            self.update_facts(&id, |f| {
                f.measured_rtf = None;
                f.measured_backend = None;
            });
        }
    }

    pub fn save_settings(&self, s: &Settings) -> Result<(), String> {
        self.store.save_settings(s).map_err(|e| e.to_string())
    }

    /// Apply the retention setting (no-op when "keep forever").
    pub fn apply_retention(&self) {
        // 0 is never offered in the UI; from a hand-edited or bad settings value it would wipe
        // all history, so it is treated like "keep forever".
        let days = self.settings.lock().unwrap().retention_days.filter(|d| *d > 0);
        if let Some(d) = days {
            let _ = self.store.purge_older_than(d, chrono::Utc::now());
        }
    }
}
