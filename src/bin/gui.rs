//! GUI binary — thin shell over the shared telemetry library.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![cfg(windows)]

use winnavi::single_instance;
use winnavi::telemetry;

fn main() -> iced::Result {
    winnavi::bootstrap();

    // Already running (window may be hidden in the tray) — just focus it.
    if single_instance::activate_existing() {
        return Ok(());
    }

    if !telemetry::is_elevated() {
        // Don't spawn a second elevated copy if the first is still coming up.
        if single_instance::activate_existing_with_retry() {
            return Ok(());
        }
        if telemetry::relaunch_elevated().is_ok() {
            return Ok(());
        }
    }

    let Some(_guard) = single_instance::try_acquire() else {
        let _ = single_instance::activate_existing_with_retry();
        return Ok(());
    };

    winnavi::maintenance::migrate_installed_paths();
    winnavi::gui::run()
}
