use tauri::{App, Manager};

pub fn setup(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    let Some(window) = app.get_webview_window("main") else {
        return Ok(());
    };

    // Windows 11: ask DWM for the Mica backdrop. The UI paints its own opaque
    // Fluent surfaces, so this is purely additive and silently ignored on
    // systems that do not support it.
    #[cfg(target_os = "windows")]
    {
        let _ = window_vibrancy::apply_mica(&window, Some(true));
    }

    let _ = window.show();

    Ok(())
}
