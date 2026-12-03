// Voxelle — local, private-first offline dictation & voice AI.
// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--mcp") {
        let allow_writes = args.iter().any(|a| a == "--mcp-allow-writes");
        if let Err(e) = voxelle_core::mcp::run_stdio_from_env(allow_writes) {
            eprintln!("[voxelle-mcp] {e}");
            std::process::exit(1);
        }
        return;
    }
    voxelle_core::run();
}
