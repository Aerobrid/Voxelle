//! Start Voxelle when the user signs in, hidden in the tray. On Windows this is the per-user Run
//! key (no admin rights). The registry, not the settings database, is the source of truth: Task
//! Manager's Startup apps page can turn the entry off behind our back (it records that under
//! `StartupApproved`), and the UI has to show what Windows will actually do.

use serde::Serialize;

/// Passed by the startup entry so a sign-in launch stays in the tray instead of opening the window.
pub const LAUNCH_ARG: &str = "--autostart";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutostartStatus {
    /// False on platforms without an implementation yet (the UI labels the control unavailable).
    pub supported: bool,
    /// Voxelle will start at sign-in.
    pub enabled: bool,
    /// An entry exists but was turned off in Task Manager (or Settings > Apps > Startup).
    pub disabled_by_system: bool,
    /// The entry starts a different copy of Voxelle (moved, reinstalled elsewhere, or a dev build).
    pub other_copy: Option<String>,
}

pub fn launched_at_login() -> bool {
    std::env::args().any(|a| a == LAUNCH_ARG)
}

/// The command line stored in the startup entry.
pub fn launch_command(exe: &str) -> String {
    format!("\"{exe}\" {LAUNCH_ARG}")
}

/// Executable path of a startup command line (quoted or bare).
pub fn command_exe(cmd: &str) -> Option<&str> {
    let cmd = cmd.trim();
    let exe = match cmd.strip_prefix('"') {
        Some(rest) => &rest[..rest.find('"')?],
        None => cmd.split_whitespace().next()?,
    };
    (!exe.is_empty()).then_some(exe)
}

/// `StartupApproved` data: the low bit of the first byte set means the user turned it off.
pub fn approved_flag_allows(data: &[u8]) -> bool {
    data.first().is_none_or(|b| b & 1 == 0)
}

fn same_path(a: &str, b: &str) -> bool {
    let norm = |s: &str| s.trim().replace('/', "\\").to_lowercase();
    norm(a) == norm(b)
}

/// Pure status from what the registry holds and which executable is running.
pub fn derive_status(run_value: Option<&str>, approved: Option<&[u8]>, current_exe: &str) -> AutostartStatus {
    let Some(cmd) = run_value else {
        return AutostartStatus { supported: true, enabled: false, disabled_by_system: false, other_copy: None };
    };
    let allowed = approved.is_none_or(approved_flag_allows);
    let other_copy = command_exe(cmd).filter(|exe| !same_path(exe, current_exe)).map(str::to_string);
    AutostartStatus { supported: true, enabled: allowed, disabled_by_system: !allowed, other_copy }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use crate::winreg::{self, HKEY, HKEY_CURRENT_USER};

    pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    pub const APPROVED_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    pub const VALUE: &str = "Voxelle";
    /// What Windows itself writes for an enabled entry.
    const APPROVED_ON: [u8; 12] = [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    /// Where the entry lives; tests point this at a scratch key instead of the real Run key.
    pub struct Location<'a> {
        pub root: HKEY,
        pub run_key: &'a str,
        pub approved_key: &'a str,
        pub value: &'a str,
    }

    pub const USER: Location<'static> =
        Location { root: HKEY_CURRENT_USER, run_key: RUN_KEY, approved_key: APPROVED_KEY, value: VALUE };

    pub fn status_at(loc: &Location, exe: &str) -> Result<AutostartStatus, String> {
        let run = winreg::read_string(loc.root, loc.run_key, loc.value)?;
        let approved = winreg::read_binary(loc.root, loc.approved_key, loc.value)?;
        Ok(derive_status(run.as_deref(), approved.as_deref(), exe))
    }

    pub fn set_at(loc: &Location, exe: &str, enabled: bool) -> Result<AutostartStatus, String> {
        if enabled {
            winreg::write_string(loc.root, loc.run_key, loc.value, &launch_command(exe))?;
            // Turning it on here is an explicit choice, so it also clears a Task Manager "off".
            if let Some(flag) = winreg::read_binary(loc.root, loc.approved_key, loc.value)? {
                if !approved_flag_allows(&flag) {
                    winreg::write_binary(loc.root, loc.approved_key, loc.value, &APPROVED_ON)?;
                }
            }
        } else {
            winreg::delete_value(loc.root, loc.run_key, loc.value)?;
            winreg::delete_value(loc.root, loc.approved_key, loc.value)?;
        }
        status_at(loc, exe)
    }
}

fn current_exe() -> Result<String, String> {
    std::env::current_exe()
        .map_err(|e| format!("could not locate Voxelle's executable: {e}"))
        .map(|p| p.display().to_string())
}

pub fn status() -> AutostartStatus {
    #[cfg(windows)]
    {
        let unknown = AutostartStatus { supported: true, enabled: false, disabled_by_system: false, other_copy: None };
        match current_exe().and_then(|exe| platform::status_at(&platform::USER, &exe)) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[voxelle] could not read the startup entry: {e}");
                unknown
            }
        }
    }
    #[cfg(not(windows))]
    AutostartStatus { supported: false, enabled: false, disabled_by_system: false, other_copy: None }
}

pub fn set(enabled: bool) -> Result<AutostartStatus, String> {
    #[cfg(windows)]
    {
        platform::set_at(&platform::USER, &current_exe()?, enabled)
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
        Err("Starting at sign-in is not available on this platform yet.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"C:\Users\First Last\AppData\Local\Voxelle\voxelle.exe";

    #[test]
    fn command_line_quotes_paths_with_spaces_and_round_trips() {
        let cmd = launch_command(EXE);
        assert_eq!(cmd, format!("\"{EXE}\" --autostart"));
        assert_eq!(command_exe(&cmd), Some(EXE));
        assert_eq!(command_exe(r"C:\Tools\voxelle.exe --autostart"), Some(r"C:\Tools\voxelle.exe"));
        assert_eq!(command_exe("\"unterminated"), None);
        assert_eq!(command_exe("   "), None);
    }

    #[test]
    fn task_manager_flag_low_bit_means_disabled() {
        assert!(approved_flag_allows(&[]));
        assert!(approved_flag_allows(&[2, 0, 0]));
        assert!(approved_flag_allows(&[6, 0]));
        assert!(!approved_flag_allows(&[3, 0, 0]));
        assert!(!approved_flag_allows(&[7]));
    }

    #[test]
    fn status_reflects_entry_task_manager_and_other_copies() {
        let off = derive_status(None, None, EXE);
        assert!(off.supported && !off.enabled && !off.disabled_by_system && off.other_copy.is_none());

        let cmd = launch_command(EXE);
        let on = derive_status(Some(&cmd), None, EXE);
        assert!(on.enabled && on.other_copy.is_none());
        // Same file, different case and slashes: still this copy.
        assert!(derive_status(Some(&cmd), Some(&[2, 0]), &EXE.to_uppercase().replace('\\', "/")).other_copy.is_none());

        let blocked = derive_status(Some(&cmd), Some(&[3, 0]), EXE);
        assert!(!blocked.enabled && blocked.disabled_by_system);

        let elsewhere = derive_status(Some("\"D:\\old\\voxelle.exe\" --autostart"), None, EXE);
        assert!(elsewhere.enabled);
        assert_eq!(elsewhere.other_copy.as_deref(), Some(r"D:\old\voxelle.exe"));
    }

    /// Exercises the real registry under a scratch key (never the actual Run key).
    #[cfg(windows)]
    #[test]
    fn registry_round_trip_on_a_scratch_key() {
        use crate::winreg;
        let base = format!(r"Software\VoxelleTest-{}", std::process::id());
        let (run_key, approved_key) = (format!(r"{base}\Run"), format!(r"{base}\Approved"));
        let loc = platform::Location {
            root: winreg::HKEY_CURRENT_USER,
            run_key: &run_key,
            approved_key: &approved_key,
            value: "Voxelle",
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            assert!(!platform::status_at(&loc, EXE).unwrap().enabled, "starts absent");

            let on = platform::set_at(&loc, EXE, true).unwrap();
            assert!(on.enabled && on.other_copy.is_none());
            assert_eq!(winreg::read_string(loc.root, &run_key, "Voxelle").unwrap(), Some(launch_command(EXE)));

            // Turned off in Task Manager: reported, then cleared by turning it on here.
            winreg::write_binary(loc.root, &approved_key, "Voxelle", &[3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
            assert!(platform::status_at(&loc, EXE).unwrap().disabled_by_system);
            assert!(platform::set_at(&loc, EXE, true).unwrap().enabled);

            let off = platform::set_at(&loc, EXE, false).unwrap();
            assert!(!off.enabled && !off.disabled_by_system);
            assert_eq!(winreg::read_string(loc.root, &run_key, "Voxelle").unwrap(), None);
            assert_eq!(winreg::read_binary(loc.root, &approved_key, "Voxelle").unwrap(), None);
            assert!(platform::set_at(&loc, EXE, false).is_ok(), "turning off twice is fine");
        }));
        cleanup_scratch_key(&base);
        result.unwrap();
    }

    #[cfg(windows)]
    fn cleanup_scratch_key(base: &str) {
        use windows_sys::Win32::System::Registry::{RegDeleteTreeW, HKEY_CURRENT_USER};
        let wide: Vec<u16> = base.encode_utf16().chain(Some(0)).collect();
        // SAFETY: NUL-terminated key name under HKCU created by this test.
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide.as_ptr()) };
    }
}
