//! OpenSolarPi ESP32-P4 binary entrypoint.
//!
//! - On ESP32-P4 (`target_os = "espidf"`): boots the FreeRTOS + MIPI-DSI + Slint firmware.
//! - On desktop (`simulator` feature): runs headless RGB565 verification / PNG screenshot capture
//!   (`--render-all <dir>`), footprint benchmark (`--benchmark`), or interactive window
//!   (`--features desktop-window [--compact]`).

#[cfg(target_os = "espidf")]
fn main() {
    open_solar_esp32::espidf_app::run_firmware();
}

#[cfg(not(target_os = "espidf"))]
fn main() {
    let args: Vec<String> = std::env::args().collect();

    if let Some(pos) = args.iter().position(|a| a == "--render-all") {
        let dir = args
            .get(pos + 1)
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from("screenshots"));
        match open_solar_esp32::simulator::run_headless_verification(Some(&dir)) {
            Ok(report) => {
                report.print();
                println!("Rendered all screens to {}", dir.display());
            }
            Err(e) => {
                eprintln!("Render failed: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    if args.iter().any(|a| a == "--benchmark") {
        match open_solar_esp32::simulator::run_headless_verification(None) {
            Ok(report) => report.print(),
            Err(e) => {
                eprintln!("Benchmark failed: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    #[cfg(feature = "desktop-window")]
    {
        let compact = args.iter().any(|a| a == "--compact" || a == "--640x480");
        let cfg_path = std::env::temp_dir().join("open-solar-esp32-sim.cfg");
        if let Err(e) = open_solar_esp32::simulator::run_interactive_window(compact, &cfg_path) {
            eprintln!("Simulator error: {e}");
            std::process::exit(1);
        }
    }

    #[cfg(not(feature = "desktop-window"))]
    {
        match open_solar_esp32::simulator::run_headless_verification(None) {
            Ok(report) => {
                report.print();
                println!("\nTip: pass `--render-all <dir>` to dump RGB565 PNGs of all 6 screens,");
                println!("     or build with `--features desktop-window` for an interactive window.");
            }
            Err(e) => {
                eprintln!("Verification failed: {e}");
                std::process::exit(1);
            }
        }
    }
}
