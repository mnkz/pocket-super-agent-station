// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Relais de statusline : traité avant toute fenêtre.
    if psas_lib::relay_main() {
        return;
    }
    psas_lib::run()
}
