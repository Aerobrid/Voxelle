//! The hardware speech recognition runs on, and noticing when it changed between runs (a GPU
//! added, removed or swapped, or a new CPU). Speed measurements are only true for the machine they
//! were taken on, so a change clears them and leaves a notice until the user re-runs the benchmark
//! or dismisses it. GPU use itself needs no reset: the GPU setting is a preference, and each launch
//! uses whatever GPU is present (or the CPU when there is none).

use serde::{Deserialize, Serialize};

use crate::app_state::AppState;
use crate::asr::{self, GpuDevice};
use crate::storage::Store;

const PROFILE_KEY: &str = "hardware_profile";
const CHANGE_KEY: &str = "hardware_change";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareProfile {
    /// GPUs whisper.cpp can use, in its order (empty on CPU-only builds or without a usable GPU).
    pub gpus: Vec<String>,
    pub cpu: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareChange {
    pub before: HardwareProfile,
    pub after: HardwareProfile,
    pub detected_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareStatus {
    pub gpu_compiled: bool,
    pub gpu_backend: Option<&'static str>,
    pub gpus: Vec<GpuDevice>,
    pub cpu: String,
    /// Detected at a startup; kept until dismissed or a benchmark re-measures this machine.
    pub change: Option<HardwareChange>,
}

pub fn current_profile() -> HardwareProfile {
    HardwareProfile {
        gpus: asr::gpu_devices().iter().map(|d| d.name.clone()).collect(),
        cpu: cpu_name(),
    }
}

/// The change to report, if any. A first run has nothing to compare against.
pub fn compare(prev: Option<HardwareProfile>, now: &HardwareProfile, at: &str) -> Option<HardwareChange> {
    let before = prev?;
    (before != *now).then(|| HardwareChange { before, after: now.clone(), detected_at: at.to_string() })
}

/// Compare `now` with the stored profile, store `now`, and persist a notice when it changed.
/// An unreadable stored profile counts as a first run.
pub fn record(store: &Store, now: &HardwareProfile, at: &str) -> Option<HardwareChange> {
    let prev = store
        .get_meta(PROFILE_KEY)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok());
    let change = compare(prev, now, at);
    if let Some(c) = &change {
        if let Ok(json) = serde_json::to_string(c) {
            let _ = store.set_meta(CHANGE_KEY, &json);
        }
    }
    if let Ok(json) = serde_json::to_string(now) {
        if let Err(e) = store.set_meta(PROFILE_KEY, &json) {
            eprintln!("[voxelle] could not save the hardware profile: {e}");
        }
    }
    change
}

pub fn pending_change(store: &Store) -> Option<HardwareChange> {
    store
        .get_meta(CHANGE_KEY)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
}

pub fn dismiss(store: &Store) -> Result<(), String> {
    store.set_meta(CHANGE_KEY, "").map_err(|e| e.to_string())
}

/// Startup check. Clears per-model speed measurements when the hardware changed.
pub fn check_at_startup(state: &AppState) -> Option<HardwareChange> {
    let change = record(&state.store, &current_profile(), &chrono::Utc::now().to_rfc3339());
    if let Some(c) = &change {
        eprintln!(
            "[voxelle] hardware changed (GPU: {:?} -> {:?}); speed measurements reset",
            c.before.gpus, c.after.gpus
        );
        state.clear_speed_measurements();
    }
    change
}

pub fn status(state: &AppState) -> HardwareStatus {
    HardwareStatus {
        gpu_compiled: asr::GPU_COMPILED,
        gpu_backend: asr::GPU_BACKEND,
        gpus: asr::gpu_devices().to_vec(),
        cpu: cpu_name(),
        change: pending_change(&state.store),
    }
}

pub fn cpu_name() -> String {
    #[cfg(windows)]
    if let Ok(Some(name)) = crate::winreg::read_string(
        crate::winreg::HKEY_LOCAL_MACHINE,
        r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
        "ProcessorNameString",
    ) {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if !name.is_empty() {
            return name;
        }
    }
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0);
    format!("{threads} logical processors")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(gpus: &[&str]) -> HardwareProfile {
        HardwareProfile { gpus: gpus.iter().map(|s| s.to_string()).collect(), cpu: "Test CPU".into() }
    }

    #[test]
    fn first_run_and_unchanged_hardware_report_nothing() {
        let now = profile(&["NVIDIA GeForce GTX 1080"]);
        assert_eq!(compare(None, &now, "t"), None);
        assert_eq!(compare(Some(now.clone()), &now, "t"), None);
    }

    #[test]
    fn gpu_added_removed_or_swapped_is_a_change() {
        let none = profile(&[]);
        let nvidia = profile(&["NVIDIA GeForce GTX 1080"]);
        let amd = profile(&["AMD Radeon RX 7800 XT"]);
        for (a, b) in [(&none, &nvidia), (&nvidia, &none), (&nvidia, &amd)] {
            let c = compare(Some(a.clone()), b, "t").expect("change");
            assert_eq!((&c.before, &c.after), (a, b));
        }
        let mut new_cpu = nvidia.clone();
        new_cpu.cpu = "Other CPU".into();
        assert!(compare(Some(nvidia), &new_cpu, "t").is_some());
    }

    #[test]
    fn notice_persists_until_dismissed() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(record(&store, &profile(&[]), "t1"), None, "first run");
        assert_eq!(pending_change(&store), None);
        assert_eq!(record(&store, &profile(&[]), "t2"), None, "same hardware");

        let change = record(&store, &profile(&["Intel Arc A770"]), "t3").expect("GPU installed");
        assert_eq!(change.detected_at, "t3");
        assert_eq!(pending_change(&store), Some(change.clone()));
        // A later normal start keeps the notice; the profile is now the new hardware.
        assert_eq!(record(&store, &profile(&["Intel Arc A770"]), "t4"), None);
        assert_eq!(pending_change(&store), Some(change));

        dismiss(&store).unwrap();
        assert_eq!(pending_change(&store), None);
    }

    #[test]
    fn unreadable_stored_profile_counts_as_first_run() {
        let store = Store::open_in_memory().unwrap();
        store.set_meta(PROFILE_KEY, "not json").unwrap();
        assert_eq!(record(&store, &profile(&["GPU"]), "t"), None);
        assert_eq!(record(&store, &profile(&[]), "t").map(|c| c.before.gpus), Some(vec!["GPU".to_string()]));
    }

    #[test]
    fn cpu_name_is_never_empty() {
        assert!(!cpu_name().trim().is_empty());
    }
}
