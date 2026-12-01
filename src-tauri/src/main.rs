#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod engine;
mod state;
mod window;

use state::AppState;

fn main() {
    // `raw-denoise.exe photo.dng` opens the file once the UI is ready.
    let startup_path = std::env::args().skip(1).find(|arg| !arg.starts_with('-'));

    tauri::Builder::default()
        .manage(AppState::new(startup_path))
        .invoke_handler(tauri::generate_handler![
            commands::stage_specs,
            commands::startup_path,
            commands::pick_image,
            commands::load_image,
            commands::load_sample,
            commands::render,
            commands::export_png,
        ])
        .setup(|app| {
            window::setup(app)?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running RAW denoise");
}
