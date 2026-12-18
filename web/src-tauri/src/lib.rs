//! SlopWorld desktop shell: a Tauri window around the Solid workspace.
//!
//! The webview never sees daemon credentials. `daemon` owns the endpoint descriptor,
//! HTTP forwarding and the daemon socket; the frontend's `TauriTransport` is its only client.

#[expect(
    clippy::unreachable,
    reason = "Tauri expands async commands that borrow state into a module-level unreachable!"
)]
mod daemon;
mod terminal;
mod window;

pub fn run() -> anyhow::Result<()> {
    tauri::Builder::default()
        .manage(daemon::Bridge::new()?)
        .manage(window::IdleInhibitor::default())
        .setup(|app| {
            use tauri::Manager;
            if let Some(main) = app.get_webview_window("main") {
                window::allow_notifications(&main);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            window::window_inhibit_idle,
            window::window_open_devtools,
            window::window_installed_fonts,
            window::window_hostname,
            window::window_find_binaries,
            daemon::daemon_http,
            daemon::daemon_http_cancel,
            daemon::daemon_connect,
            daemon::daemon_send,
            daemon::daemon_close,
            terminal::terminal_clipboard_read,
            terminal::terminal_clipboard_write,
            terminal::terminal_clipboard_png,
            terminal::terminal_font_fallbacks,
            terminal::terminal_open_url,
        ])
        .run(tauri::generate_context!())?;
    Ok(())
}
